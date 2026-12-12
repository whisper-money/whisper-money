//! `WidgetErrorController`: keeps the runtime error a user widget raised on the dashboard, so the
//! agent that wrote it can read it and fix it without the user copying it.

use laravel::prelude::*;
use serde_json::{Map, Value};

use crate::models::{User, WidgetDefinition, WidgetDefinitionPolicy};
use crate::rules::{RawInput, filled, php_numeric, trimmed_input};
use crate::services::widgets::definitions;

/// `StoreWidgetErrorRequest`: the error as the runtime's error boundary reports it, with the
/// revision that ran, and the error to keep.
// @parity form-request:App\Http\Requests\Widgets\StoreWidgetErrorRequest
fn validated_error(body: &Value) -> laravel::Result<(u32, Map<String, Value>)> {
    let mut input = RawInput::default();
    let revision = input.integer("revision", body.get("revision"));
    // `min:1` runs even after `integer` fails, measuring the value as Laravel's `getSize()` does.
    if filled(body.get("revision")) && body.get("revision").is_some_and(|value| numeric_size(value) < 1.0) {
        input.reject("revision", "The revision field must be at least 1.");
    }
    let phase = input
        .required("phase", body.get("phase"))
        .and_then(|phase| input.one_of("phase", phase, &["load", "render"]).map(str::to_owned));
    let message = input
        .required("message", body.get("message"))
        .and_then(|message| input.text("message", message, 2000).map(str::to_owned));
    let mut nullable = |field: &str| match body.get(field) {
        None | Some(Value::Null) => Some(Value::Null),
        Some(value) => input
            .text(field, value, 8000)
            .map(|text| Value::String(text.to_owned())),
    };
    let stack = nullable("stack");
    let component_stack = nullable("componentStack");

    let checked = (|| {
        let error = Map::from_iter([
            ("phase".to_owned(), Value::String(phase?)),
            ("message".to_owned(), Value::String(message?)),
            ("stack".to_owned(), stack?),
            ("component_stack".to_owned(), component_stack?),
        ]);
        // `(int)` of the validated value, which `min:1` keeps positive.
        Some((u32::try_from(revision?).unwrap_or(u32::MAX), error))
    })();

    Ok(input.validated(checked)?)
}

/// What `min` compares on a field with a numeric rule: the number, a list's count, else the length
/// of the value as text.
#[allow(clippy::cast_precision_loss, reason = "a count or a length, far below 2^52")]
fn numeric_size(value: &Value) -> f64 {
    match value {
        Value::Number(number) => number.as_f64().unwrap_or_default(),
        Value::String(text) => php_numeric(text).unwrap_or(text.chars().count() as f64),
        Value::Bool(true) => 1.0,
        Value::Bool(false) | Value::Null => 0.0,
        Value::Array(items) => items.len() as f64,
        Value::Object(entries) => entries.len() as f64,
    }
}

/// `204` whether the error was kept or dropped as stale: the page has nothing to do either way.
// @parity route:POST /widgets/{widget}/errors
pub async fn store(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<StatusCode> {
    let widget: WidgetDefinition = request.model("widget").await?;
    let (revision, error) = validated_error(&trimmed_input(request.parse()?))?;
    user.authorize(WidgetDefinitionPolicy::view, &widget).await?;

    definitions::record_error(&widget, revision, error).await?;

    Ok(StatusCode::NO_CONTENT)
}
