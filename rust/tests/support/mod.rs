//! What the cross-checks against PHP share: replaying the rows a fixture generator left, and
//! pointing at where two payloads part; and the Chromium the cards are drawn with.

#![allow(dead_code, reason = "each test binary uses its own share of the helpers")]

pub mod chromium;
pub mod logs;

use laravel::db;
use serde_json::{Value, json};

/// Inserts a scenario's rows as PHP left them. Rates are shared by every user: each scenario
/// brings its own.
///
/// # Errors
///
/// Fails when an insert fails.
pub async fn replay(statements: &Value) -> laravel::Result<()> {
    let mut sql = String::from("SET FOREIGN_KEY_CHECKS=0;DELETE FROM exchange_rates;");
    for statement in statements.as_array().expect("inserts") {
        sql.push_str(statement.as_str().expect("an insert"));
        sql.push(';');
    }
    sql.push_str("SET FOREIGN_KEY_CHECKS=1;");
    db::default_connection()?
        .query(db::AssertSqlSafe(sql))
        .unprepared()
        .await?;

    Ok(())
}

/// `json_encode` writes a float without a fraction as an integer: `1.000` is `1`.
pub fn whole_floats_as_integers(value: &mut Value) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(whole_floats_as_integers),
        Value::Object(fields) => fields.values_mut().for_each(whole_floats_as_integers),
        Value::Number(number) if number.is_f64() => {
            let float = number.as_f64().unwrap_or_default();
            if float.fract() == 0.0 {
                #[allow(clippy::cast_possible_truncation, reason = "a confidence, at most 1")]
                let whole = float as i64;
                *value = json!(whole);
            }
        }
        _ => {}
    }
}

/// The first place two values differ, as a path.
pub fn first_difference(path: &str, rust: &Value, php: &Value) -> Option<String> {
    match (rust, php) {
        (Value::Object(rust), Value::Object(php)) => {
            for key in rust.keys().chain(php.keys()) {
                let (left, right) = (
                    rust.get(key).unwrap_or(&Value::Null),
                    php.get(key).unwrap_or(&Value::Null),
                );
                if rust.contains_key(key) != php.contains_key(key) {
                    return Some(format!(
                        "{path}.{key}: only in {}",
                        if rust.contains_key(key) { "rust" } else { "php" }
                    ));
                }
                if let Some(found) = first_difference(&format!("{path}.{key}"), left, right) {
                    return Some(found);
                }
            }
            None
        }
        (Value::Array(rust), Value::Array(php)) if rust.len() == php.len() => rust
            .iter()
            .zip(php)
            .enumerate()
            .find_map(|(index, (left, right))| first_difference(&format!("{path}[{index}]"), left, right)),
        _ if rust == php => None,
        _ => {
            let shown = |value: &Value| value.to_string().chars().take(300).collect::<String>();
            Some(format!("{path}: rust {} php {}", shown(rust), shown(php)))
        }
    }
}
