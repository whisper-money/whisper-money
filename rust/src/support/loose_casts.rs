//! Casts of a decoded JSON value to an integer, float, boolean or string, for loosely typed input: a
//! model's answer, a bank's payload, a form field. They give what PHP's `(int)`, `(float)`, `(bool)`,
//! `(string)` and `is_numeric()` give, so the same input is still stored as the same value.

use serde_json::Value;

use crate::rules::{cast_to_float, cast_to_int, numeric_value};

/// As an integer: a string gives its leading number; a list or an object gives 0 when empty, else
/// 1.
#[must_use]
#[allow(clippy::cast_possible_truncation, reason = "truncating is the point")]
pub fn int(value: &Value) -> i64 {
    match value {
        Value::Null => 0,
        Value::Bool(flag) => i64::from(*flag),
        Value::Number(number) => number.as_i64().unwrap_or_else(|| {
            number
                .as_f64()
                .filter(|float| float.is_finite())
                .map_or(0, |float| float as i64)
        }),
        Value::String(text) => cast_to_int(text),
        Value::Array(items) => i64::from(!items.is_empty()),
        Value::Object(fields) => i64::from(!fields.is_empty()),
    }
}

/// As a float: a string gives its leading number; a list or an object gives 0 when empty, else 1.
#[must_use]
#[allow(clippy::cast_precision_loss, reason = "the nearest float will do")]
pub fn float(value: &Value) -> f64 {
    match value {
        Value::Null => 0.0,
        Value::Bool(flag) => f64::from(u8::from(*flag)),
        Value::Number(number) => number.as_f64().unwrap_or_default(),
        Value::String(text) => cast_to_float(text),
        Value::Array(items) => f64::from(u8::from(!items.is_empty())),
        Value::Object(fields) => f64::from(u8::from(!fields.is_empty())),
    }
}

/// Whether the value is truthy: anything but null, false, zero, `""`, `"0"` and an empty list or
/// object.
#[must_use]
pub fn bool(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(flag) => *flag,
        Value::Number(number) => number.as_f64().is_some_and(|float| float != 0.0),
        Value::String(text) => !text.is_empty() && text != "0",
        Value::Array(items) => !items.is_empty(),
        Value::Object(fields) => !fields.is_empty(),
    }
}

/// A scalar as text: null and false are empty, true is `1`. `None` for a list or an object.
#[must_use]
pub fn string(value: &Value) -> Option<String> {
    match value {
        Value::Null => Some(String::new()),
        Value::Bool(flag) => Some(if *flag { "1".to_owned() } else { String::new() }),
        Value::Number(number) => Some(number.to_string()),
        Value::String(text) => Some(text.clone()),
        Value::Array(_) | Value::Object(_) => None,
    }
}

/// Whether the value is a number, or text that reads as one.
#[must_use]
pub fn is_numeric(value: &Value) -> bool {
    match value {
        Value::Number(_) => true,
        Value::String(text) => numeric_value(text).is_some(),
        _ => false,
    }
}

/// A decoded JSON value where a list and an object are the same kind of array: an empty object
/// becomes `[]`, and an object keyed `"0"`, `"1"`… in order becomes a list.
#[must_use]
pub fn as_decoded_array(value: &Value) -> Value {
    match value {
        Value::Array(items) => Value::Array(items.iter().map(as_decoded_array).collect()),
        Value::Object(fields) => {
            let is_list = fields.keys().enumerate().all(|(index, key)| *key == index.to_string());
            if is_list {
                Value::Array(fields.values().map(as_decoded_array).collect())
            } else {
                Value::Object(
                    fields
                        .iter()
                        .map(|(key, field)| (key.clone(), as_decoded_array(field)))
                        .collect(),
                )
            }
        }
        scalar => scalar.clone(),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn casts_loosely() {
        assert_eq!(int(&json!("3.9")), 3);
        assert_eq!(int(&json!(2.7)), 2);
        assert_eq!(int(&json!(true)), 1);
        assert_eq!(int(&json!("abc")), 0);
        assert!((float(&json!(" 0.95abc")) - 0.95).abs() < f64::EPSILON);
        assert!((float(&json!("x"))).abs() < f64::EPSILON);
        assert!(!bool(&json!("0")));
        assert!(bool(&json!("false")));
        assert!(!bool(&json!([])));
        assert!(is_numeric(&json!(" 1e2")));
        assert!(!is_numeric(&json!("none")));
        assert_eq!(string(&json!(12)).as_deref(), Some("12"));
    }
}
