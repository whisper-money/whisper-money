//! `App\Http\Controllers\AccountBalanceController`: the balance history the accounts page reads
//! and writes over `/api`, behind the session.

use std::collections::BTreeMap;

use laravel::db;
use laravel::model::{create, row};
use laravel::pagination::Paginator;
use laravel::prelude::*;
use laravel::time::civil::Date;
use laravel::validation::{Field, Rule, RuleError, Rules, Sometimes, ValidatesRequest, ValidationRule};
use serde_json::json;

use crate::enums::AccountType;
use crate::models::{Account, AccountBalance, AccountPolicy, User};
use crate::rules::{StorableDate, parse_day};

/// `StoreAccountBalanceRequest`.
///
/// Partial: see [`StorableDate`] for the dates it refuses that PHP takes.
// @parity form-request:App\Http\Requests\StoreAccountBalanceRequest partial
#[laravel::input]
pub struct StoreBalance {
    #[validate(
        required.message("The balance date is required."),
        StorableDate.message("The balance date must be a valid date.")
    )]
    balance_date: String,
    #[validate(
        required.message("The balance is required."),
        invalid = "The balance must be an integer."
    )]
    balance: i64,
    #[validate(invalid = "The invested amount field must be an integer.")]
    invested_amount: Sometimes<Option<i64>>,
}

impl ValidatesRequest for StoreBalance {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        request.authenticated().await
    }

    async fn rules(&self, request: &Request, rules: Rules) -> laravel::Result<Rules> {
        refuse_credit_card(request, rules, "balance").await
    }
}

/// `UpdateCurrentAccountBalanceRequest`.
// @parity form-request:App\Http\Requests\UpdateCurrentAccountBalanceRequest
#[laravel::input]
pub struct CurrentBalance {
    #[validate(
        required.message("The balance is required."),
        invalid = "The balance must be an integer."
    )]
    balance: i64,
    #[validate(invalid = "The invested amount field must be an integer.")]
    invested_amount: Sometimes<Option<i64>>,
}

impl ValidatesRequest for CurrentBalance {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        request.authenticated().await
    }

    async fn rules(&self, request: &Request, rules: Rules) -> laravel::Result<Rules> {
        refuse_credit_card(request, rules, "balance").await
    }
}

/// `StoreAccountBalancesBulkRequest`: a balance a day, for an import that carries one, at most
/// 5,000 a request.
///
/// Partial: see [`StorableDate`] for the dates it refuses that PHP takes.
// @parity form-request:App\Http\Requests\StoreAccountBalancesBulkRequest partial
#[laravel::input]
pub struct BulkBalances {
    #[validate(required, max_items(5000))]
    balances: Vec<BulkBalance>,
}

/// One day of [`BulkBalances`].
#[laravel::input]
pub struct BulkBalance {
    #[validate(required, StorableDate, label = "balance date")]
    balance_date: String,
    #[validate(required, label = "balance", invalid = "The balance field must be an integer.")]
    balance: i64,
    #[validate(label = "invested amount", invalid = "The invested amount field must be an integer.")]
    invested_amount: Option<i64>,
}

impl ValidatesRequest for BulkBalances {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        request.authenticated().await
    }

    async fn rules(&self, request: &Request, rules: Rules) -> laravel::Result<Rules> {
        refuse_credit_card(request, rules, "balances").await
    }
}

// @parity route:GET /api/accounts/{account}/balances
pub async fn index(
    Authenticated(user): Authenticated<User>,
    account: Account,
) -> laravel::Result<Json<Paginator<AccountBalance>>> {
    user.authorize(AccountPolicy::view, &account).await?;

    let balances = account
        .balances()
        .order_by(AccountBalance::balance_date.desc())
        .paginate(50)
        .await?;

    Ok(Json(balances))
}

// @parity route:POST /api/accounts/{account}/balances
pub async fn store(
    Authenticated(user): Authenticated<User>,
    account: Account,
    Valid(form): Valid<StoreBalance>,
) -> laravel::Result<Response> {
    user.authorize(AccountPolicy::update, &account).await?;

    let date = parse_day(&form.balance_date).or_abort(422)?;
    let (balance, _) = record(&account, date, form.balance, form.invested_amount).await?;

    Ok((StatusCode::CREATED, Json(json!({ "data": balance }))).into_response())
}

/// Writes many days at once, each replacing the balance already on its day. A day that comes
/// twice keeps its last balance, and an invested amount is kept only on a type that tracks one.
// @parity route:POST /api/accounts/{account}/balances/bulk
pub async fn store_many(
    Authenticated(user): Authenticated<User>,
    account: Account,
    Valid(form): Valid<BulkBalances>,
) -> laravel::Result<Response> {
    user.authorize(AccountPolicy::update, &account).await?;

    let keeps_invested = account.r#type.supports_invested_amount();
    let mut by_day = BTreeMap::new();
    for balance in form.balances {
        let date = parse_day(&balance.balance_date).or_abort(422)?;
        by_day.insert(
            date,
            (balance.balance, balance.invested_amount.filter(|_| keeps_invested)),
        );
    }
    let written = by_day.len();

    db::transaction(async |_| {
        let (with_invested, without_invested): (Vec<_>, Vec<_>) =
            by_day.iter().partition(|(_, (_, invested))| invested.is_some());

        for chunk in without_invested.chunks(1000) {
            let rows = chunk.iter().map(|(date, (balance, _))| {
                row!(AccountBalance {
                    account_id: account.id,
                    balance_date: **date,
                    balance: *balance,
                    derived: false,
                    import_id: None::<laravel::str::Uuid>,
                })
            });
            AccountBalance::upsert(
                rows,
                (AccountBalance::account_id, AccountBalance::balance_date),
                (
                    AccountBalance::balance,
                    AccountBalance::derived,
                    AccountBalance::import_id,
                ),
            )
            .await?;
        }

        for chunk in with_invested.chunks(1000) {
            let rows = chunk.iter().map(|(date, (balance, invested))| {
                row!(AccountBalance {
                    account_id: account.id,
                    balance_date: **date,
                    balance: *balance,
                    invested_amount: *invested,
                    derived: false,
                    import_id: None::<laravel::str::Uuid>,
                })
            });
            AccountBalance::upsert(
                rows,
                (AccountBalance::account_id, AccountBalance::balance_date),
                (
                    AccountBalance::balance,
                    AccountBalance::derived,
                    AccountBalance::import_id,
                    AccountBalance::invested_amount,
                ),
            )
            .await?;
        }

        Ok(())
    })
    .await?;

    Ok((StatusCode::CREATED, Json(json!({ "written": written }))).into_response())
}

/// Writes the balance on the owner's today.
// @parity route:PUT /api/accounts/{account}/balance/current
pub async fn update_current(
    Authenticated(user): Authenticated<User>,
    account: Account,
    Valid(form): Valid<CurrentBalance>,
) -> laravel::Result<Json<serde_json::Value>> {
    user.authorize(AccountPolicy::update, &account).await?;

    let today = account.owner_today().await?;
    let (balance, _) = record(&account, today, form.balance, form.invested_amount).await?;

    Ok(Json(json!({ "data": balance })))
}

// @parity route:DELETE /api/accounts/{account}/balances/{accountBalance}
pub async fn destroy(
    Authenticated(user): Authenticated<User>,
    account: Account,
    account_balance: AccountBalance,
) -> laravel::Result<StatusCode> {
    user.authorize(AccountPolicy::update, &account).await?;

    if account_balance.account_id != account.id {
        laravel::abort!(404);
    }
    account_balance.delete().await?;

    Ok(StatusCode::NO_CONTENT)
}

/// The user's own figure for the day, replacing the one there: `AccountBalance::updateOrCreate`.
/// An invested amount left out leaves the stored one alone, where a `null` clears it. No longer
/// `derived`, so the backwards balance walk stops recalculating the day. Says whether the day was
/// new (`wasRecentlyCreated`).
pub(crate) async fn record(
    account: &Account,
    date: Date,
    balance: i64,
    invested_amount: Sometimes<Option<i64>>,
) -> laravel::Result<(AccountBalance, bool)> {
    let existing = account
        .balances()
        .filter(AccountBalance::balance_date.eq(date))
        .first()
        .await?;

    let Some(mut existing) = existing else {
        let created = create!(AccountBalance {
            account_id: account.id,
            balance_date: date,
            balance: balance,
            derived: false,
            invested_amount: invested_amount.present().copied().flatten(),
        })
        .await?;
        return Ok((created, true));
    };

    let mut changes = existing.update().balance(balance).derived(false);
    if let Sometimes::Present(invested_amount) = invested_amount {
        changes = changes.invested_amount(invested_amount);
    }
    changes.await?;

    Ok((existing, false))
}

/// `RefusesCreditCardBalance`: a credit card has a limit instead of a balance, so a balance
/// written for one is refused under `field`, even a blank one, as PHP's `after()` hook adds the
/// error whatever was sent. Another user's card is left to the handler's `403`, so a validation
/// error doesn't reveal its type first.
///
/// Partial: a field that fails `required` gets only that error, where PHP adds this one too.
async fn refuse_credit_card(request: &Request, rules: Rules, field: &'static str) -> laravel::Result<Rules> {
    let account: Account = request.model("account").await?;
    let owned = match request.user::<User>().await? {
        Some(user) => user.can(AccountPolicy::update, &account).await?,
        None => false,
    };
    if !owned || account.r#type.has_balance() {
        return Ok(rules);
    }

    Ok(rules.field(field, [Rule::custom(NoBalance)]))
}

struct NoBalance;

impl ValidationRule for NoBalance {
    /// Refused even when blank, like the error PHP adds after validating.
    fn implicit(&self) -> bool {
        true
    }

    async fn validate(&self, field: &Field<'_>) -> Result<(), RuleError> {
        Err(field.reject(AccountType::NO_BALANCE_MESSAGE))
    }
}
