//! `WidgetStateController`: writes one state key of a user widget, from the widget on the dashboard
//! (`useWidgetState`). The page has already drawn the new value; it only needs to hear when the
//! write was refused, to take it back.

use laravel::prelude::*;
use serde_json::{Value, json};

use crate::models::{User, WidgetDefinition, WidgetDefinitionPolicy};
use crate::rules::{RawInput, trimmed_input};
use crate::services::widgets::state;

/// `UpdateWidgetStateRequest`: `key` is `required|string|max:64` and `value` `present`. The value
/// is read as sent, past the middleware that would trim it or turn `""` into null.
// @parity form-request:App\Http\Requests\Widgets\UpdateWidgetStateRequest
fn validated_write(body: Value, content: Option<&[u8]>) -> laravel::Result<(String, Value)> {
    let raw_value = content
        .and_then(|content| serde_json::from_slice::<Value>(content).ok())
        .and_then(|mut sent| sent.as_object_mut().and_then(|sent| sent.remove("value")));
    let body = trimmed_input(body);
    let mut input = RawInput::default();
    let key = input
        .required("key", body.get("key"))
        .and_then(|key| input.text("key", key, 64).map(str::to_owned));
    let value = raw_value.or_else(|| body.get("value").cloned());
    if value.is_none() {
        input.reject("value", "The value field must be present.");
    }

    Ok(input.validated(key.zip(value))?)
}

/// Writes the key and answers it as the widget now holds it.
// @parity route:PATCH /widgets/{widget}/state
pub async fn update(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Json<Value>> {
    let widget: WidgetDefinition = request.model("widget").await?;
    let (key, value) = validated_write(request.parse()?, request.content().map(|content| &content[..]))?;
    user.authorize(WidgetDefinitionPolicy::write_state, &widget).await?;

    let widget = match state::set_state(widget.id, vec![(key.clone(), value)]).await? {
        Ok(widget) => widget,
        Err(invalid) => return Err(invalid.into_validation("value").into()),
    };
    let entry = widget
        .state_entries()
        .remove(&key)
        .expect("a key just written is declared");

    Ok(Json(
        json!({ "key": key, "value": entry["value"], "updated_at": entry["updated_at"] }),
    ))
}
