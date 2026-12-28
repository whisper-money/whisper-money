//! `App\Services\Widgets\WidgetStateSchema` and `WidgetDefinitionService::setState()`: the state a
//! widget's manifest declares under `state`, each key with its type and default, and the values
//! the user (from the widget) or their agent writes to it.
//!
//! A key is a string, a number, a boolean, a list of one of those (`array`) or an object of one of
//! those by string keys (`record`); `of` names the item type of the last two. The values are read
//! as PHP decodes them, into arrays: `{"0": "a"}` is a list and `[1, 2]` a record keyed `0` and
//! `1`, and each is stored as PHP encodes it back.

use laravel::db;
use laravel::prelude::*;
use laravel::str::Uuid;
use serde_json::{Map, Value};

use super::InvalidWidget;
use crate::models::{WidgetDefinition, model_date};
use crate::support::json_encoding;

/// The most the values of one widget may weigh together, as JSON.
pub const MAX_BYTES: usize = 16_384;

/// The longest key a `record` value may have.
pub const MAX_RECORD_KEY_LENGTH: usize = 100;

/// The declarations of one manifest, in its order.
pub struct WidgetStateSchema<'a> {
    declarations: Option<&'a Map<String, Value>>,
}

impl<'a> WidgetStateSchema<'a> {
    #[must_use]
    pub fn of(manifest: &'a Value) -> Self {
        Self {
            declarations: manifest.get("state").and_then(Value::as_object),
        }
    }

    fn declarations(&self) -> impl Iterator<Item = (&'a String, &'a Value)> + use<'a> {
        self.declarations.into_iter().flatten()
    }

    fn keys(&self) -> Vec<&'a str> {
        self.declarations().map(|(key, _)| key.as_str()).collect()
    }

    /// Why `value` cannot be kept under `key`, or `None` when it can.
    #[must_use]
    pub fn error_for(&self, key: &str, value: &Value) -> Option<String> {
        let Some(declaration) = self.declarations.and_then(|declarations| declarations.get(key)) else {
            let keys = self.keys();
            return Some(if keys.is_empty() {
                format!("The widget declares no state key \"{key}\": its manifest has no state.")
            } else {
                format!(
                    "The widget declares no state key \"{key}\". It declares: {}.",
                    keys.join(", ")
                )
            });
        };

        value_error(declaration, value)
    }

    /// Every declared key's value: the stored one, else the default (`values()`). A record is an
    /// object, even an empty one.
    #[must_use]
    pub fn values(&self, stored: Option<&Value>) -> Map<String, Value> {
        self.declarations()
            .map(|(key, declaration)| {
                let value = stored
                    .and_then(|stored| stored.get(key))
                    .map_or_else(|| default_of(declaration), |entry| reencoded(entry["value"].clone()));
                let value = if kind(declaration) == "record" {
                    as_object(value)
                } else {
                    value
                };

                (key.clone(), value)
            })
            .collect()
    }

    /// The stored keys this schema still declares with a value it accepts: what a widget keeps when
    /// its manifest changes (`keep()`).
    #[must_use]
    pub fn keep(&self, stored: Option<&Value>) -> Map<String, Value> {
        stored
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .filter(|(key, entry)| self.error_for(key, &entry["value"]).is_none())
            .map(|(key, entry)| (key.clone(), entry.clone()))
            .collect()
    }
}

fn kind(declaration: &Value) -> &str {
    declaration["type"].as_str().unwrap_or_default()
}

/// Why `value` is not of the type `declaration` says, or `None` when it is (`valueError()`).
#[must_use]
pub fn value_error(declaration: &Value, value: &Value) -> Option<String> {
    let kind = kind(declaration);
    let of = declaration["of"].as_str().unwrap_or("string");

    match kind {
        "array" => (!array_entries(value).is_some_and(|(is_list, items)| is_list && all_of_type(&items, of)))
            .then(|| format!("It must be a list of {of}s.")),
        "record" => (!array_entries(value)
            .is_some_and(|(_, items)| has_record_keys(&items) && all_of_type(&items, of)))
        .then(|| format!("It must be an object of {of}s, by keys of 1 to {MAX_RECORD_KEY_LENGTH} characters.")),
        _ => (!is_of_type(value, kind)).then(|| format!("It must be a {kind}.")),
    }
}

/// The default of a declaration: its own, else the empty value of its type (`defaultOf()`).
#[must_use]
pub fn default_of(declaration: &Value) -> Value {
    if let Some(default) = declaration.get("default") {
        return reencoded(default.clone());
    }

    match kind(declaration) {
        "string" => Value::String(String::new()),
        "number" => Value::from(0),
        "boolean" => Value::Bool(false),
        _ => Value::Array(Vec::new()),
    }
}

/// How much `values` weigh together, as PHP's JSON (`bytes()`).
#[must_use]
pub fn bytes(values: &Map<String, Value>) -> usize {
    json_encoding::encode(&Value::Object(values.clone())).len()
}

/// A JSON array or object as a PHP array: its keys (an object's numeric ones read as integers, as
/// `json_decode` does) and whether they run `0, 1, 2…` (`array_is_list()`).
pub(crate) fn array_entries(value: &Value) -> Option<(bool, Vec<(String, &Value)>)> {
    let items: Vec<(String, &Value)> = match value {
        Value::Array(items) => items
            .iter()
            .enumerate()
            .map(|(index, item)| (index.to_string(), item))
            .collect(),
        Value::Object(entries) => entries.iter().map(|(key, item)| (key.clone(), item)).collect(),
        _ => return None,
    };
    let is_list = items
        .iter()
        .enumerate()
        .all(|(index, (key, _))| *key == index.to_string());

    Some((is_list, items))
}

/// `value` as PHP's `json_encode` writes back what `json_decode` read: an object whose keys run
/// `0, 1, 2…` becomes a list, an empty object `[]`, and a whole float an integer (`2.0` is `2`).
#[must_use]
pub fn reencoded(value: Value) -> Value {
    match value {
        Value::Object(entries) => {
            let is_list = array_entries(&Value::Object(entries.clone())).is_some_and(|(is_list, _)| is_list);
            let entries = entries.into_iter().map(|(key, item)| (key, reencoded_number(item)));
            if is_list {
                Value::Array(entries.map(|(_, item)| item).collect())
            } else {
                Value::Object(entries.collect())
            }
        }
        Value::Array(items) => Value::Array(items.into_iter().map(reencoded_number).collect()),
        value => reencoded_number(value),
    }
}

/// A whole float as PHP's `json_encode` writes it, without its fraction, short of the exponent
/// form it takes from `1.0e+15`.
#[allow(
    clippy::cast_possible_truncation,
    reason = "only whole floats short of 1e15 are cast"
)]
fn reencoded_number(value: Value) -> Value {
    match value.as_f64() {
        Some(float) if value.is_f64() && float.fract() == 0.0 && float.abs() < 1e15 => Value::from(float as i64),
        _ => value,
    }
}

/// PHP's `(object)` of an array: a list keyed by position.
fn as_object(value: Value) -> Value {
    match value {
        Value::Array(items) => Value::Object(
            items
                .into_iter()
                .enumerate()
                .map(|(index, item)| (index.to_string(), item))
                .collect(),
        ),
        value => value,
    }
}

fn all_of_type(items: &[(String, &Value)], kind: &str) -> bool {
    items.iter().all(|(_, item)| is_of_type(item, kind))
}

fn is_of_type(value: &Value, kind: &str) -> bool {
    match kind {
        "string" => value.is_string(),
        "number" => value.is_number(),
        "boolean" => value.is_boolean(),
        _ => false,
    }
}

fn has_record_keys(items: &[(String, &Value)]) -> bool {
    items
        .iter()
        .all(|(key, _)| (1..=MAX_RECORD_KEY_LENGTH).contains(&key.chars().count()))
}

/// Writes state keys of `widget`: each value checked against the key its manifest declares, the
/// latest write of a key winning and the others left as they are (`setState()`).
///
/// # Errors
///
/// Fails when the database can't be read or written.
pub async fn set_state(
    widget: Uuid,
    values: Vec<(String, Value)>,
) -> laravel::Result<Result<WidgetDefinition, InvalidWidget>> {
    let written = db::transaction(async |_| {
        let locked = WidgetDefinition::query()
            .filter(WidgetDefinition::id.eq(widget))
            .lock_for_update()
            .first()
            .await?
            .or_abort(404)?;
        let schema = WidgetStateSchema::of(&locked.manifest);
        let problems: Vec<_> = values
            .iter()
            .filter_map(|(key, value)| {
                schema
                    .error_for(key, value)
                    .map(|message| (format!("state.{key}"), message))
            })
            .collect();
        if !problems.is_empty() {
            return Ok(Err(InvalidWidget {
                errors: problems
                    .into_iter()
                    .map(|(path, message)| super::WidgetProblem {
                        path,
                        message,
                        hint: None,
                    })
                    .collect(),
            }));
        }

        let mut state = match locked.state.clone() {
            Some(Value::Object(state)) => state,
            _ => Map::new(),
        };
        let now = laravel::now().timestamp();
        let written_at = model_date::iso8601(now);
        for (key, value) in values {
            state.insert(
                key,
                serde_json::json!({ "value": reencoded(value), "updated_at": written_at }),
            );
        }

        let weights: Map<String, Value> = state
            .iter()
            .map(|(key, entry)| (key.clone(), entry["value"].clone()))
            .collect();
        if bytes(&weights) > MAX_BYTES {
            return Ok(Err(InvalidWidget::at(
                "state",
                format!(
                    "The widget's state would weigh more than {} bytes of JSON, the most a widget may keep.",
                    with_thousands_separators(MAX_BYTES)
                ),
                Some("Keep less in it: drop entries that are no longer needed."),
            )));
        }

        // An Eloquent builder update, which stamps `updated_at` too.
        WidgetDefinition::query()
            .filter(WidgetDefinition::id.eq(widget))
            .update()
            .state(Some(Value::Object(state)))
            .updated_at(Some(now))
            .await?;

        Ok(Ok(()))
    })
    .await?;

    match written {
        Ok(()) => Ok(Ok(WidgetDefinition::find(widget).await?.or_abort(404)?)),
        Err(invalid) => Ok(Err(invalid)),
    }
}

/// PHP's `number_format()` of a count: thousands set apart by commas.
fn with_thousands_separators(count: usize) -> String {
    let digits = count.to_string();
    let mut out = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }

    out
}
