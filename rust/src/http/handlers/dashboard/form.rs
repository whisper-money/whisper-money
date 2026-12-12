//! The rules the dashboard and widget form requests share (`ValidatesDashboardName`, the reorders'
//! ids, `Rule::exists`), read off the decoded body as Laravel
//! reads it: a value of the wrong type fails the rule PHP's would, with PHP's message.

use laravel::db;
use laravel::prelude::*;
use laravel::str::Uuid;
use serde_json::Value;

use crate::rules::{RawInput, attribute, laravel_size, php_loosely_equal, trimmed_input};

/// The body as the `web` group's middleware leave it: strings trimmed, blank ones null.
///
/// # Errors
///
/// Fails when the body can't be decoded.
pub fn body(request: &Request) -> laravel::Result<Value> {
    Ok(trimmed_input(request.parse()?))
}

/// `ValidatesDashboardName`: `required|string|max:60`.
pub fn dashboard_name(input: &mut RawInput, body: &Value) -> Option<String> {
    let value = input.required("name", body.get("name"))?;
    let text = value.as_str();
    if text.is_none() {
        input.reject("name", "The name field must be a string.");
    }
    if laravel_size(value) > 60 {
        input.reject("name", "The name field must not be greater than 60 characters.");
        return None;
    }

    text.map(str::to_owned)
}

/// `ids: required|array|max:{max}` and `ids.*: distinct|string|exists:{table},id,{column},{owner}`,
/// the list a reorder sends: its values, in order, once every one names a row of the owner's.
///
/// # Errors
///
/// Fails, as a `422`, with every message PHP gives; and when the database can't be read.
pub async fn owned_ids(body: &Value, max: usize, table: &str, column: &str, owner: Uuid) -> laravel::Result<Vec<Uuid>> {
    let mut input = RawInput::default();
    let Some(value) = input.required("ids", body.get("ids")) else {
        return Err(input.into_errors().into());
    };
    let items: Vec<(String, &Value)> = match value {
        Value::Array(items) => items
            .iter()
            .enumerate()
            .map(|(index, item)| (index.to_string(), item))
            .collect(),
        Value::Object(entries) => entries.iter().map(|(key, item)| (key.clone(), item)).collect(),
        _ => {
            input.reject("ids", "The ids field must be an array.");
            Vec::new()
        }
    };
    if laravel_size(value) > max {
        input.reject("ids", &format!("The ids field must not have more than {max} items."));
    }

    let mut ids = Vec::with_capacity(items.len());
    for (key, item) in &items {
        let field = format!("ids.{key}");
        let duplicated = items
            .iter()
            .any(|(other_key, other)| other_key != key && php_loosely_equal(item, other));
        if duplicated {
            input.reject(
                &field,
                &format!("The {} field has a duplicate value.", attribute(&field)),
            );
        }
        if !item.is_string() {
            input.reject(&field, &format!("The {} field must be a string.", attribute(&field)));
        }
        // Laravel skips `exists` on a field that already failed a rule.
        if duplicated || !item.is_string() {
            continue;
        }
        let id = item.as_str().unwrap_or_default();
        if exists(table, column, owner, id).await? {
            ids.extend(id.parse::<Uuid>().ok());
        } else {
            input.reject(&field, &format!("The selected {} is invalid.", attribute(&field)));
        }
    }

    Ok(input.validated(Some(ids))?)
}

/// `Rule::exists($table, 'id')->where($column, $owner)`, which Laravel only reaches with text: it
/// skips the rule on a field that failed `string` or `uuid` first.
///
/// # Errors
///
/// Fails when the database can't be read.
pub async fn exists(table: &str, column: &str, owner: Uuid, id: &str) -> laravel::Result<bool> {
    db::table(table)
        .filter(db::col(column).eq(owner.to_string()) & db::col("id").eq(id.to_owned()))
        .exists()
        .await
}

/// Gives each row of `ids` the position of its place in the list, in one transaction: `place`
/// writes one, scoped to the rows the list may name.
///
/// # Errors
///
/// Fails when the database can't be written.
pub async fn set_positions<F, Fut>(ids: Vec<Uuid>, place: F) -> laravel::Result<()>
where
    F: Fn(Uuid, u32) -> Fut + Send + Sync,
    Fut: Future<Output = laravel::Result<()>> + Send,
{
    db::transaction(async |_| {
        for (position, id) in ids.iter().enumerate() {
            place(*id, u32::try_from(position)?).await?;
        }

        Ok(())
    })
    .await
}

/// A `422` with one message, as a check in a form request's `after()` adds it.
pub fn invalid(field: &str, message: &str) -> laravel::Error {
    let mut input = RawInput::default();
    input.reject(field, message);

    input.into_errors().into()
}
