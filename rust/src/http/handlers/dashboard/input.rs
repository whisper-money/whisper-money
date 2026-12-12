//! The rules the dashboard and widget form requests share, read off the decoded body as Laravel
//! reads it: a value of the wrong type fails the rule PHP's would, with PHP's message.

use laravel::db;
use laravel::prelude::*;
use laravel::str::Uuid;
use serde_json::Value;

use crate::rules::{RawInput, attribute, php_numeric, trimmed_input};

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
    if size(value) > 60 {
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
    if size(value) > max {
        input.reject("ids", &format!("The ids field must not have more than {max} items."));
    }

    let mut ids = Vec::with_capacity(items.len());
    for (key, item) in &items {
        let field = format!("ids.{key}");
        let duplicated = items
            .iter()
            .any(|(other_key, other)| other_key != key && loosely_equal(item, other));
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

/// What Laravel's `max` measures: a list's items, else the length of the value as text.
pub fn size(value: &Value) -> usize {
    match value {
        Value::Array(items) => items.len(),
        Value::Object(entries) => entries.len(),
        Value::String(text) => text.chars().count(),
        Value::Number(number) => number.to_string().chars().count(),
        Value::Bool(true) => 1,
        Value::Bool(false) | Value::Null => 0,
    }
}

/// PHP 8's `==`, which `distinct` compares with.
pub fn loosely_equal(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Bool(_), _) | (_, Value::Bool(_)) => truthy(left) == truthy(right),
        (Value::Null, Value::Null) => true,
        (Value::Null, Value::String(text)) | (Value::String(text), Value::Null) => text.is_empty(),
        (Value::Null, other) | (other, Value::Null) => !truthy(other),
        (Value::Number(left), Value::Number(right)) => left.as_f64() == right.as_f64(),
        (Value::Number(number), Value::String(text)) | (Value::String(text), Value::Number(number)) => {
            match php_numeric(text) {
                Some(parsed) => number.as_f64() == Some(parsed),
                None => number.to_string() == *text,
            }
        }
        (Value::String(left), Value::String(right)) => match (php_numeric(left), php_numeric(right)) {
            (Some(left), Some(right)) => left == right,
            _ => left == right,
        },
        _ => left == right,
    }
}

/// PHP's `(bool)`.
fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(boolean) => *boolean,
        Value::Number(number) => number.as_f64().is_some_and(|number| number != 0.0),
        Value::String(text) => !text.is_empty() && text != "0",
        Value::Array(items) => !items.is_empty(),
        Value::Object(entries) => !entries.is_empty(),
    }
}
