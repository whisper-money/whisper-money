//! `App\Http\Controllers\Widgets`: what the dashboard sends back about the user widgets it draws,
//! the runtime errors they raise and the state the user writes from them.

pub mod data;
pub mod errors;
pub mod revisions;
pub mod state;

use serde_json::Value;

use crate::rules::{RawInput, filled, numeric_value};

/// `revision: required|integer|min:1`, as the error reports and the revert send it: the number,
/// once valid.
fn revision(input: &mut RawInput, body: &Value) -> Option<i64> {
    let revision = input.integer("revision", body.get("revision"));
    // `min:1` runs even after `integer` fails, measuring the value as Laravel's `getSize()` does.
    if filled(body.get("revision")) && body.get("revision").is_some_and(|value| numeric_size(value) < 1.0) {
        input.reject("revision", "The revision field must be at least 1.");
    }

    revision
}

/// What `min` compares on a field with a numeric rule: the number, a list's count, else the length
/// of the value as text.
#[allow(clippy::cast_precision_loss, reason = "a count or a length, far below 2^52")]
fn numeric_size(value: &Value) -> f64 {
    match value {
        Value::Number(number) => number.as_f64().unwrap_or_default(),
        Value::String(text) => numeric_value(text).unwrap_or(text.chars().count() as f64),
        Value::Bool(true) => 1.0,
        Value::Bool(false) | Value::Null => 0.0,
        Value::Array(items) => items.len() as f64,
        Value::Object(entries) => entries.len() as f64,
    }
}
