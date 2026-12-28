//! `Api\V1\AccountBalanceController` with `AccountBalanceResource`, `StoreAccountBalanceRequest`
//! and `AccountBalanceRecorder`: an account's balance snapshots, one a day.

use laravel::prelude::*;
use laravel::validation::Sometimes;
use serde_json::{Value, json};

use super::cursor::{self, Direction, Order};
use super::input::{self, ApiInput, Rule, Validator, filled_text, int_value, is_empty};
use super::{owned, space_of};
use crate::actions::account_balances::{self, Recorded};
use crate::enums::AccountType;
use crate::models::{Account, AccountBalance, User};
use crate::support::date_parsing;

/// The most recent day first.
const LATEST_FIRST: Order = &[("balance_date", Direction::Desc), ("id", Direction::Desc)];

/// The account's balance snapshots, the most recent day first.
// @parity route:GET /api/v1/accounts/{account}/balances
pub async fn index(
    Authenticated(mut user): Authenticated<User>,
    Params(id): Params<String>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let space = space_of(&mut user, &ApiInput::query(&request)).await?;
    let account = owned(Account::query(), &user, &space, &id).await?;
    let query = AccountBalance::query().filter(AccountBalance::account_id.eq(account.id));

    cursor::paginate(&request, "account_balances", query, LATEST_FIRST, resource).await
}

/// Records what a manual account held on a day (today by default), replacing the day's snapshot:
/// `201` when it adds one, `200` when it replaces one. A bank-connected account and a credit card
/// are refused under `account`.
// @parity route:POST /api/v1/accounts/{account}/balances
// @parity form-request:App\Http\Requests\Api\V1\StoreAccountBalanceRequest
pub async fn store(
    Authenticated(mut user): Authenticated<User>,
    Params(id): Params<String>,
    mut request: Request,
) -> laravel::Result<Response> {
    let input = ApiInput::read(&mut request).await?;
    let space = space_of(&mut user, &input).await?;
    let account = owned(Account::query(), &user, &space, &id).await?;

    let mut validator = Validator::new(&input);
    field_rules(&mut validator);
    validator.refuse_unknown_fields();
    if let Some(reason) = unwritable(&account) {
        validator.add("account", reason);
    }
    validator.finish()?;

    let (data, created) = record(&account, &input).await?;
    let status = if created { StatusCode::CREATED } else { StatusCode::OK };

    Ok((status, Json(json!({ "data": data }))).into_response())
}

/// `AccountBalanceRecorder::rules`.
pub(crate) fn field_rules(validator: &mut Validator<'_>) {
    validator
        .field("balance", &[Rule::Required, Rule::Integer])
        .field(
            "balance_date",
            &[
                Rule::Sometimes,
                Rule::Check(&input::date),
                Rule::Check(&input::storable_date),
            ],
        )
        .field("invested_amount", &[Rule::Sometimes, Rule::Nullable, Rule::Integer]);
}

/// Records the validated input as the account's balance of the day sent (today when none is),
/// and gives it back as [`resource`] shows it, with whether the day was new.
///
/// # Errors
///
/// Fails when the balance can't be written, or the database can't store the day.
pub(crate) async fn record(account: &Account, input: &ApiInput) -> laravel::Result<(Value, bool)> {
    // An invested amount sent empty leaves the stored one alone.
    let invested_amount = input
        .get("invested_amount")
        .filter(|value| !is_empty(value))
        .map_or(Sometimes::Missing, |value| Sometimes::Present(Some(int_value(value))));
    let balance = int_value(input.get("balance").unwrap_or(&Value::Null));
    let sent = filled_text(input.get("balance_date"));
    let Recorded { balance, created } = match &sent {
        Some(sent) => account_balances::record_as_sent(account, sent, balance, invested_amount).await?,
        None => account_balances::record(account, account.owner_today().await?, balance, invested_amount).await?,
    };
    let mut data = resource(&balance);
    // A new balance answers with the day Eloquent's date cast reads in the date sent (a number is
    // a Unix timestamp to it), as the model isn't read back.
    if let Some(sent) = sent.filter(|_| created) {
        let held = date_parsing::eloquent_date(&sent, laravel::now().timestamp()).or_abort(500)?;
        data["balance_date"] = json!(held.date_string());
    }

    Ok((data, created))
}

/// `AccountBalanceResource`.
// @parity api-resource:App\Http\Resources\V1\AccountBalanceResource
fn resource(balance: &AccountBalance) -> Value {
    json!({
        "id": balance.id,
        "account_id": balance.account_id,
        "balance_date": balance.balance_date.to_string(),
        "balance": balance.balance,
        "invested_amount": balance.invested_amount,
        "derived": balance.derived,
    })
}

/// `AccountBalanceRecorder::unwritableErrors`: a connected account's balances come from the bank,
/// and a credit card has none.
pub(crate) fn unwritable(account: &Account) -> Option<&'static str> {
    if account.is_connected() {
        return Some(
            "That account is connected to a bank, so its balances come from the sync and a manual snapshot would be overwritten. Only non-connected (manual) accounts accept balances.",
        );
    }

    (!account.r#type.has_balance()).then_some(AccountType::NO_BALANCE_MESSAGE)
}
