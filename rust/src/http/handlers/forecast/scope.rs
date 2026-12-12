//! `App\Http\Requests\Forecast\Concerns\ScopesForecastEdits` and the checks the forecast's write
//! requests share: the row is the user's and lives in the space they are in (anything else reads
//! as a row that does not exist), the accounts named are ones the forecast includes, and the
//! numbers are in range.

use laravel::db::{self, col};
use laravel::prelude::*;
use laravel::str::Uuid;
use serde_json::Value;

use crate::models::concerns::{Archivable, SoftDeletes};
use crate::models::{Account, AccountPolicy, ForecastItem, ForecastItemPolicy, Transaction, TransactionPolicy, User};
use crate::rules::{RawInput, attribute, laravel_uuid, trimmed_input};
use crate::services::forecast::plan;

/// The largest amount an edit takes, in minor units: far beyond any real balance, well inside the
/// columns.
pub const MAX_AMOUNT: i64 = 100_000_000_000_000;

/// The largest amount the review takes.
pub const MAX_REVIEW_AMOUNT: i64 = 1_000_000_000_000;

/// The request's body as the `web` group's middleware leave it.
pub fn body(request: &Request) -> laravel::Result<Value> {
    Ok(trimmed_input(request.parse()?))
}

/// The 404 every row the user can't change reads as: one that is gone or archived, or lives in
/// another space (`abortUnlessEditable…()`, `abortUnlessOwned()`).
fn editable(allowed: bool, usable: bool, row_space: Option<Uuid>, space_id: Uuid) -> laravel::Result<()> {
    if allowed && usable && row_space == Some(space_id) {
        Ok(())
    } else {
        Err(laravel::abort(404))
    }
}

/// `abortUnlessEditableItem()`: a line of the user's, in their space, not archived or deleted.
pub async fn editable_item(user: &User, space_id: Uuid, item: &ForecastItem) -> laravel::Result<()> {
    let allowed = user.can(ForecastItemPolicy::update, item).await?;

    editable(
        allowed,
        !item.is_deleted() && !item.is_archived(),
        item.space_id,
        space_id,
    )
}

/// `abortUnlessEditableAccount()`: an account of the user's, in their space, not archived or deleted.
pub async fn editable_account(user: &User, space_id: Uuid, account: &Account) -> laravel::Result<()> {
    let allowed = user.can(AccountPolicy::update, account).await?;

    editable(
        allowed,
        !account.is_deleted() && !account.is_archived(),
        account.space_id,
        space_id,
    )
}

/// `abortUnlessOwned()` on a transaction.
pub async fn owned_transaction(user: &User, space_id: Uuid, transaction: &Transaction) -> laravel::Result<()> {
    let allowed = user.can(TransactionPolicy::update, transaction).await?;

    editable(allowed, !transaction.is_deleted(), transaction.space_id, space_id)
}

/// The ids of the accounts the forecast includes, as `Rule::in()` takes them (`includedAccount()`).
pub async fn included_accounts(user_id: Uuid, space_id: Uuid) -> laravel::Result<Vec<String>> {
    let settings = plan::settings(user_id, space_id).await?;

    Ok(plan::included(user_id, space_id, &settings)
        .await?
        .into_iter()
        .map(|account| account.id.to_string())
        .collect())
}

/// `Rule::exists('categories', 'id')->where('user_id', ...)`, which looks at deleted rows too;
/// `top_level` adds `whereNull('parent_id')`.
pub async fn owns_category(user_id: Uuid, id: &str, top_level: bool) -> laravel::Result<bool> {
    let Some(id) = laravel_uuid(id) else {
        return Ok(false);
    };
    let mut condition = col("id").eq(id) & col("user_id").eq(user_id);
    if top_level {
        condition &= col("parent_id").is_null();
    }

    db::table("categories").filter(condition).exists().await
}

/// The value of a nullable field: `None` when it is missing or `null`.
#[must_use]
pub fn nullable<'a>(body: &'a Value, field: &str) -> Option<&'a Value> {
    body.get(field).filter(|value| !value.is_null())
}

/// `string|in:<ids>` on a value already known to be present: the account it names.
pub fn account(input: &mut RawInput, field: &str, value: &Value, allowed: &[String]) -> Option<Uuid> {
    let Some(id) = value.as_str() else {
        input.reject(field, &format!("The {} field must be a string.", attribute(field)));
        return None;
    };
    if !allowed.iter().any(|allowed| allowed == id) {
        input.reject(field, &format!("The selected {} is invalid.", attribute(field)));
        return None;
    }

    laravel_uuid(id)
}

/// `integer|min:<min>|max:<max>` on a value already known to be present.
pub fn integer_between(input: &mut RawInput, field: &str, value: &Value, min: i64, max: i64) -> Option<i64> {
    let number = input.integer(field, Some(value))?;
    let name = attribute(field);
    if number < min {
        input.reject(field, &format!("The {name} field must be at least {min}."));
        return None;
    }
    if number > max {
        input.reject(field, &format!("The {name} field must not be greater than {max}."));
        return None;
    }

    Some(number)
}

/// `date_format:Y-m`: a month, written exactly so: four digits, a dash, two digits from 01 to 12.
pub fn month(input: &mut RawInput, field: &str, value: &Value) -> Option<String> {
    let text = value.as_str().filter(|text| {
        let digits = |part: &str| part.bytes().all(|byte| byte.is_ascii_digit());
        text.split_once('-').is_some_and(|(year, month)| {
            year.len() == 4
                && digits(year)
                && month.len() == 2
                && digits(month)
                && (1..=12).contains(&month.parse::<u8>().unwrap_or(0))
        })
    });
    if text.is_none() {
        input.reject(
            field,
            &format!("The {} field must match the format Y-m.", attribute(field)),
        );
    }

    text.map(str::to_owned)
}

/// `Rule::enum(...)` over the values of `E`: one of `choices`.
pub fn choice<T: serde::de::DeserializeOwned>(
    input: &mut RawInput,
    field: &str,
    value: &Value,
    choices: &[&str],
) -> Option<T> {
    let text = input.one_of(field, value, choices)?;

    serde_json::from_value(Value::String(text.to_owned())).ok()
}
