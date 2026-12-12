//! `Api\V1\AccountBalanceController` with `AccountBalanceResource`, `StoreAccountBalanceRequest`
//! and `AccountBalanceRecorder`: an account's balance snapshots, one a day.

use laravel::prelude::*;
use laravel::validation::Sometimes;
use serde_json::{Value, json};

use super::cursor::{self, Direction, Order};
use super::input::{ApiInput, Rule, Validator, int_value, php_string};
use super::{owned, space_of};
use crate::enums::AccountType;
use crate::http::handlers::account_balances::record;
use crate::models::{Account, AccountBalance, User};
use crate::rules::parse_day;

/// The most recent day first.
const LATEST_FIRST: Order = &[("balance_date", Direction::Desc), ("id", Direction::Desc)];

const MIN_YEAR: i64 = 1900;
const MAX_YEAR: i64 = 9999;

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
///
/// Partial: PHP's `date` takes anything `strtotime` reads (`tomorrow`, `10 September 2026`…),
/// which is refused here.
// @parity route:POST /api/v1/accounts/{account}/balances partial
// @parity form-request:App\Http\Requests\Api\V1\StoreAccountBalanceRequest partial
pub async fn store(
    Authenticated(mut user): Authenticated<User>,
    Params(id): Params<String>,
    mut request: Request,
) -> laravel::Result<Response> {
    let input = ApiInput::read(&mut request).await?;
    let space = space_of(&mut user, &input).await?;
    let account = owned(Account::query(), &user, &space, &id).await?;

    let mut validator = Validator::new(&input);
    validator
        .field("balance", &[Rule::Required, Rule::Integer])
        .field(
            "balance_date",
            &[Rule::Sometimes, Rule::Check(&valid_date), Rule::Check(&storable_date)],
        )
        .field("invested_amount", &[Rule::Sometimes, Rule::Nullable, Rule::Integer])
        .refuse_unknown_fields();
    if let Some(reason) = unwritable(&account) {
        validator.add("account", reason);
    }
    validator.finish()?;

    let date = match input.get("balance_date") {
        Some(value) => parse_day(&php_string(value)).or_abort(422)?,
        None => account.owner_today().await?,
    };
    let invested_amount = match input.get("invested_amount") {
        Some(value) if !value.is_null() => Sometimes::Present(Some(int_value(value))),
        _ => Sometimes::Missing,
    };
    let (balance, created) = record(
        &account,
        date,
        int_value(input.get("balance").unwrap_or(&Value::Null)),
        invested_amount,
    )
    .await?;
    let status = if created { StatusCode::CREATED } else { StatusCode::OK };

    Ok((status, Json(json!({ "data": resource(&balance) }))).into_response())
}

/// `AccountBalanceResource`.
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
fn unwritable(account: &Account) -> Option<&'static str> {
    if account.is_connected() {
        return Some(
            "That account is connected to a bank, so its balances come from the sync and a manual snapshot would be overwritten. Only non-connected (manual) accounts accept balances.",
        );
    }

    (!account.r#type.has_balance()).then_some(AccountType::NO_BALANCE_MESSAGE)
}

/// Laravel's `date`: a day, as [`parse_day`] reads one.
fn valid_date(value: &Value) -> Option<String> {
    let readable = value.as_str().and_then(parse_day).is_some();

    (!readable).then(|| "The :attribute field must be a valid date.".to_owned())
}

/// `App\Rules\StorableDate`: the year written, or else the one read, from 1900 to 9999. A value
/// that is no date at all is left to `date`.
fn storable_date(value: &Value) -> Option<String> {
    let text = value.as_str()?;
    let digits: String = text.trim_start().chars().take_while(char::is_ascii_digit).collect();
    let separated = text
        .trim_start()
        .chars()
        .nth(digits.len())
        .is_some_and(|separator| matches!(separator, '-' | '/' | '.'));
    let year = if digits.len() >= 4 && separated {
        digits.parse::<i64>().ok()
    } else {
        parse_day(text).map(|day| i64::from(day.year()))
    }?;

    (!(MIN_YEAR..=MAX_YEAR).contains(&year))
        .then(|| format!("The :attribute must be a date between {MIN_YEAR} and {MAX_YEAR}."))
}
