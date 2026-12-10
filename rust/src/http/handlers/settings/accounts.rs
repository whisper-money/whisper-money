//! `App\Http\Controllers\Settings\AccountController`: creating, editing and deleting an account
//! from the accounts page. The old "Manage accounts" page it replaced is a redirect now.

use laravel::model::update;
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::validation::{Rule, Rules, Sometimes, ValidRequest, ValidatesRequest, invalid};

use crate::actions::accounts::{self, AccountChanges, NewAccount};
use crate::currencies;
use crate::enums::AccountType;
use crate::http::handlers::{back, previous_path, translate, undeleted};
use crate::models::concerns::SoftDeletes;
use crate::models::{Account, AccountPolicy, Bank, Transaction, User};

/// Far above any real card, low enough to stay clear of the column's range.
const MAX_CREDIT_LIMIT: i64 = 1_000_000_000_000_000;

/// `StoreAccountRequest`.
///
/// Partial: the real estate and loan fields aren't validated, as the detail they fill isn't
/// written yet (see [`accounts`]).
// @parity form-request:App\Http\Requests\Settings\StoreAccountRequest partial
#[laravel::input]
pub struct StoreAccount {
    #[validate(required)]
    name: String,
    #[validate(exists(Bank::id), invalid = "The selected bank id is invalid.")]
    bank_id: Option<Uuid>,
    #[validate(required)]
    currency_code: String,
    #[validate(required, invalid = "The selected type is invalid.")]
    r#type: AccountType,
    #[validate(invalid = "The balance field must be an integer.")]
    balance: Option<i64>,
    #[validate(invalid = "The invested amount field must be an integer.")]
    invested_amount: Option<i64>,
    #[validate(invalid = "The credit limit field must be an integer.")]
    credit_limit: Sometimes<Option<i64>>,
}

impl ValidatesRequest for StoreAccount {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        request.authenticated().await
    }

    /// A first account sets the user's own currency, so it is limited to the ones a user may
    /// keep their totals in. A card has a limit instead of a balance.
    async fn rules(&self, request: &Request, rules: Rules) -> laravel::Result<Rules> {
        let user: User = request.user().await?.or_abort(401)?;
        let has_accounts = Account::query()
            .filter(Account::user_id.eq(user.id) & Account::not_deleted())
            .exists()
            .await?;
        let codes = currencies::CURRENCIES
            .iter()
            .filter(|currency| {
                if has_accounts {
                    currency.allows_account
                } else {
                    currency.allows_primary
                }
            })
            .map(|currency| currency.code);

        let rules = rules.field("currency_code", [Rule::one_of(codes)]);
        if self.r#type.has_balance() {
            return Ok(rules);
        }

        Ok(rules.field("credit_limit", [Rule::min_value(1), Rule::max_value(MAX_CREDIT_LIMIT)]))
    }
}

/// `UpdateAccountRequest`. A connected account keeps the bank and currency of its connection.
///
/// Partial: the real estate and loan fields aren't validated, as the detail they fill isn't
/// written yet (see [`accounts`]).
// @parity form-request:App\Http\Requests\Settings\UpdateAccountRequest partial
#[laravel::input]
pub struct UpdateAccount {
    #[validate(required)]
    name: String,
    #[validate(invalid = "The selected bank id is invalid.")]
    bank_id: Sometimes<Option<Uuid>>,
    #[validate(required)]
    currency_code: String,
    #[validate(required, invalid = "The selected type is invalid.")]
    r#type: AccountType,
    #[validate(
        min_value(1),
        max_value(100),
        invalid = "The ownership percentage field must be an integer."
    )]
    ownership_percentage: Sometimes<i64>,
    #[validate(invalid = "The ownership applies to balance field must be true or false.")]
    ownership_applies_to_balance: Sometimes<bool>,
}

impl ValidatesRequest for UpdateAccount {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        request.authenticated().await
    }

    async fn rules(&self, request: &Request, rules: Rules) -> laravel::Result<Rules> {
        let account: Account = request.model("account").await?;
        if !account.is_connected() {
            let codes = currencies::CURRENCIES
                .iter()
                .filter(|currency| currency.allows_account)
                .map(|currency| currency.code);

            return Ok(rules
                .field("bank_id", [Rule::exists(Bank::id)])
                .field("currency_code", [Rule::one_of(codes)]));
        }

        let bank_id = account.bank_id.map(|bank_id| bank_id.to_string()).unwrap_or_default();

        Ok(rules
            .field("bank_id", [Rule::required(), Rule::one_of([bank_id])])
            .field("currency_code", [Rule::one_of([account.currency_code])]))
    }
}

// @parity route:GET /settings/accounts
pub async fn index() -> Redirect {
    Redirect::to(laravel::url::to("/accounts")).permanent()
}

/// Creates the account and sends the user back to the page they were on, or answers a JSON
/// request (the onboarding form) with the account.
// @parity route:POST /settings/accounts partial
// Partial: see `crate::actions::accounts` for what creating an account doesn't do yet.
pub async fn store(
    Authenticated(user): Authenticated<User>,
    input: ValidRequest<StoreAccount>,
) -> laravel::Result<Response> {
    let (form, request) = input.into_parts();
    let account = accounts::create(
        &user,
        NewAccount {
            name: form.name,
            bank_id: form.bank_id,
            currency_code: form.currency_code,
            r#type: form.r#type,
            balance: form.balance,
            invested_amount: form.invested_amount,
            credit_limit: form.credit_limit,
        },
    )
    .await?;

    if request.wants_json() {
        return Ok((StatusCode::CREATED, Json(account)).into_response());
    }

    Ok(Redirect::to(laravel::url::to(&previous_path(&request))).into_response())
}

// @parity route:PATCH /settings/accounts/{account} partial
// Partial: see `crate::actions::accounts` for what editing an account doesn't do yet.
pub async fn update(
    Authenticated(user): Authenticated<User>,
    account: Account,
    input: ValidRequest<UpdateAccount>,
) -> laravel::Result<Redirect> {
    let (form, request) = input.into_parts();
    let mut account = undeleted(account)?;
    user.authorize(AccountPolicy::update, &account).await?;
    // The request's rules skip a field it leaves out, so a connected account's bank is required here...
    if account.is_connected() && form.bank_id.is_missing() {
        invalid!(bank_id => "The bank id field is required.");
    }

    let changes = AccountChanges {
        name: form.name,
        bank_id: form.bank_id,
        currency_code: form.currency_code,
        r#type: form.r#type,
        ownership_percentage: match form.ownership_percentage {
            Sometimes::Present(percentage) => Sometimes::Present(i8::try_from(percentage).unwrap_or(100)),
            Sometimes::Missing => Sometimes::Missing,
        },
        ownership_applies_to_balance: form.ownership_applies_to_balance,
    };
    accounts::update(&mut account, changes).await?;

    Ok(back(&request))
}

/// Deletes the account and its transactions. A connected account has to be archived first:
/// archiving detaches it from the bank, which deleting doesn't do.
// @parity route:DELETE /settings/accounts/{account}
pub async fn destroy(Authenticated(user): Authenticated<User>, account: Account) -> laravel::Result<Redirect> {
    let mut account = undeleted(account)?;
    user.authorize(AccountPolicy::delete, &account).await?;

    if account.is_connected() {
        laravel::abort!(
            403,
            "{}",
            translate("Archive this account first: it is still connected to your bank.")
        );
    }

    let now = laravel::now().timestamp();
    Transaction::query()
        .filter(Transaction::account_id.eq(account.id) & Transaction::not_deleted())
        .update()
        .deleted_at(now)
        .await?;
    update!(account { deleted_at: now }).await?;

    Ok(Redirect::to(laravel::url::to("/accounts")))
}
