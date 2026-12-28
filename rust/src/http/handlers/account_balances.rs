//! `App\Http\Controllers\AccountBalanceController`: the balance history the accounts page reads
//! and writes over `/api`, behind the session.

use std::collections::BTreeMap;

use laravel::db;
use laravel::model::row;
use laravel::pagination::Paginator;
use laravel::prelude::*;
use laravel::validation::{Field, RuleError, Rules, Sometimes, ValidatesRequest, ValidationRule};
use serde_json::{Value, json};

use crate::actions::account_balances::{self, Recorded};
use crate::enums::AccountType;
use crate::http::handlers::api_v1::input::{self, ApiInput, Rule, Validator, int_value, cast_to_string};
use crate::models::{Account, AccountBalance, AccountPolicy, User};
use crate::support::date_parsing;

/// `StoreAccountBalanceRequest`.
// @parity form-request:App\Http\Requests\StoreAccountBalanceRequest
async fn validate_store(user: &User, account: &Account, input: &ApiInput) -> laravel::Result<()> {
    let date = |value: &Value| input::date(value).map(|_| "The balance date must be a valid date.".to_owned());

    let mut validator = Validator::new(input);
    validator
        .message("balance_date.required", "The balance date is required.")
        .message("balance.required", "The balance is required.")
        .message("balance.integer", "The balance must be an integer.")
        .field(
            "balance_date",
            &[Rule::Required, Rule::Check(&date), Rule::Check(&input::storable_date)],
        )
        .field("balance", &[Rule::Required, Rule::Integer])
        .field("invested_amount", &[Rule::Nullable, Rule::Integer]);
    if refuses_balance(user, account).await? {
        validator.add("balance", AccountType::NO_BALANCE_MESSAGE);
    }

    validator.finish()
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
        refuse_credit_card(request, rules).await
    }
}

/// `StoreAccountBalancesBulkRequest`: a balance a day, for an import that carries one, at most
/// 5,000 a request.
// @parity form-request:App\Http\Requests\StoreAccountBalancesBulkRequest
async fn validate_store_many(user: &User, account: &Account, input: &ApiInput) -> laravel::Result<()> {
    let mut validator = Validator::new(input);
    validator
        .named("balances.*.balance_date", "balance date")
        .named("balances.*.balance", "balance")
        .named("balances.*.invested_amount", "invested amount")
        .field("balances", &[Rule::Required, Rule::Array, Rule::List, Rule::Max(5000)])
        .wildcard(
            "balances.*.balance_date",
            &[
                Rule::Required,
                Rule::Check(&input::date),
                Rule::Check(&input::storable_date),
            ],
        )
        .wildcard("balances.*.balance", &[Rule::Required, Rule::Integer])
        .wildcard("balances.*.invested_amount", &[Rule::Nullable, Rule::Integer]);
    if refuses_balance(user, account).await? {
        validator.add("balances", AccountType::NO_BALANCE_MESSAGE);
    }

    validator.finish()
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
    mut request: Request,
) -> laravel::Result<Response> {
    let input = ApiInput::read(&mut request).await?;
    validate_store(&user, &account, &input).await?;
    user.authorize(AccountPolicy::update, &account).await?;

    let sent = input.get("balance_date").map(cast_to_string).unwrap_or_default();
    let Recorded { balance, created } = account_balances::record_as_sent(
        &account,
        &sent,
        input.get("balance").map(int_value).unwrap_or_default(),
        input.sent("invested_amount", |value| Some(int_value(value))),
    )
    .await?;
    let mut data = serde_json::to_value(balance)?;
    // A new balance answers with the day Eloquent's date cast reads in the date sent (a number is
    // a Unix timestamp to it), as the model isn't read back.
    if created {
        let held = date_parsing::eloquent_date(&sent, laravel::now().timestamp()).or_abort(500)?;
        data["balance_date"] = json!(held.date_string());
        if let Some(fields) = data.as_object_mut().filter(|_| !input.has("invested_amount")) {
            fields.remove("invested_amount");
        }
    }

    Ok((StatusCode::CREATED, Json(json!({ "data": data }))).into_response())
}

/// Writes many days at once, each replacing the balance already on its day. A day that comes
/// twice keeps its last balance, and an invested amount is kept only on a type that tracks one.
// @parity route:POST /api/accounts/{account}/balances/bulk
pub async fn store_many(
    Authenticated(user): Authenticated<User>,
    account: Account,
    mut request: Request,
) -> laravel::Result<Response> {
    let input = ApiInput::read(&mut request).await?;
    validate_store_many(&user, &account, &input).await?;
    user.authorize(AccountPolicy::update, &account).await?;

    let keeps_invested = account.r#type.supports_invested_amount();
    let mut by_day = BTreeMap::new();
    for balance in input.list("balances") {
        let day = balance.get("balance_date").and_then(input::lenient_day).or_abort(500)?;
        let figure = |field: &str| balance.get(field).filter(|value| !value.is_null()).map(int_value);
        by_day.insert(
            day,
            (
                figure("balance").unwrap_or_default(),
                figure("invested_amount").filter(|_| keeps_invested),
            ),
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
    let Recorded { balance, .. } =
        account_balances::record(&account, today, form.balance, form.invested_amount).await?;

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

/// `RefusesCreditCardBalance`: a credit card has a limit instead of a balance, so a balance
/// written for one is refused under `field`, even a blank one, as PHP's `after()` hook adds the
/// error whatever was sent. Another user's card is left to the handler's `403`, so a validation
/// error doesn't reveal its type first.
///
/// Partial: a field that fails `required` gets only that error, where PHP adds this one too.
async fn refuse_credit_card(request: &Request, rules: Rules) -> laravel::Result<Rules> {
    let account: Account = request.model("account").await?;
    let refused = match request.user::<User>().await? {
        Some(user) => refuses_balance(&user, &account).await?,
        None => false,
    };

    Ok(if refused {
        rules.field("balance", [laravel::validation::Rule::custom(NoBalance)])
    } else {
        rules
    })
}

/// Whether the account takes no balance, which only its owner is told: someone else's is the
/// handler's 403 to give.
async fn refuses_balance(user: &User, account: &Account) -> laravel::Result<bool> {
    Ok(!account.r#type.has_balance() && user.can(AccountPolicy::update, account).await?)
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
