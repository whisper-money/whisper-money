//! `App\Services\AutomationRules\RuleConditions`: which JsonLogic condition objects a rule written
//! through `/api/v1/automation-rules` (and the rule MCP tools) may hold. Anything outside the
//! operators and variables both rule engines understand would save fine and then silently match
//! nothing, so it is refused with a message the caller can act on.

use serde_json::Value;

use super::json_logic::{Key, LooseValue};
use crate::support::{json_encoding, money};

const SUPPORTED_OPERATORS: [&str; 11] = ["and", "or", "!", "==", "!=", ">", ">=", "<", "<=", "in", "var"];

const SUPPORTED_VARIABLES: [&str; 9] = [
    "description",
    "notes",
    "creditor_name",
    "debtor_name",
    "account_name",
    "bank_name",
    "category",
    "transaction_date",
    "amount",
];

/// The format, for the MCP schema (`RuleConditions::Description`).
pub const DESCRIPTION: &str = r#"A single JsonLogic object. {"and":[...]} and {"or":[...]} take a list of
conditions and nest freely, so an "any of these, but not that" rule is one
"and" whose items are an "or" and a negation.
Variables, all lowercase: description, notes, creditor_name, debtor_name,
account_name, bank_name, category, transaction_date (YYYY-MM-DD) and amount.
description is the text the transaction arrived with from the bank or the
import, even after the user renames it.
Note: amount here is in MAJOR units (e.g. 12.50), not the minor units every
other tool takes. Text is compared lowercased, so write values in lowercase.
One condition per operator:
contains {"in":["netflix",{"var":"description"}]};
does not contain {"!":{"in":["netflix",{"var":"description"}]}};
equals {"==":[{"var":"creditor_name"},"netflix international b.v."]};
is not {"!=":[{"var":"creditor_name"},"netflix international b.v."]};
is empty {"==":[{"var":"creditor_name"},null]};
is not empty {"!=":[{"var":"creditor_name"},null]};
greater/less than {">":[{"var":"amount"},100]} and {"<":[{"var":"amount"},0]};
amount equals / is not {"==":[{"var":"amount"},-14]} and {"!=":[{"var":"amount"},-14]}
(signed: an expense is negative, so a 14 charge is -14).
"does not contain" and "is not" also match a transaction whose field is empty
or null, which is what an exception usually means.
Example, either merchant and only expenses:
{"and":[{"or":[{"in":["uber",{"var":"description"}]},{"in":["cabify",{"var":"description"}]}]},{"<":[{"var":"amount"},0]}]}
Example, an exception: everything from amazon except the prime subscription:
{"and":[{"in":["amazon",{"var":"description"}]},{"!":{"in":["amazon prime",{"var":"description"}]}}]}
Example, an amount exception: every github charge except the 14 subscription:
{"and":[{"in":["github",{"var":"description"}]},{"!=":[{"var":"amount"},-14]}]}
Only these operators are accepted: and, or, !, ==, !=, >, >=, <, <=, in, var."#;

/// How deep the objects and lists of a condition may nest.
const MAX_DEPTH: usize = 20;

/// How many objects and lists a condition may hold in all.
const MAX_NODES: usize = 500;

/// `RuleConditions::error`: why `conditions` (as `json_decode($json, true)` reads it) isn't a
/// condition object the rule engines can act on, or `None` when it is. `key` names the field.
#[must_use]
pub fn error(conditions: &Value, key: &str) -> Option<String> {
    let conditions = LooseValue::from(conditions);
    match &conditions {
        LooseValue::Array(entries) if !entries.is_empty() && !is_list(entries) => {}
        _ => return Some(format!("{key} must be a non-empty JsonLogic object.")),
    }

    node_error(&conditions, 1, &mut 0)
}

fn node_error(node: &LooseValue, depth: usize, nodes: &mut usize) -> Option<String> {
    let LooseValue::Array(entries) = node else {
        return None;
    };

    *nodes += 1;
    if depth > MAX_DEPTH {
        return Some(format!("The conditions nest more than {MAX_DEPTH} levels deep."));
    }
    if *nodes > MAX_NODES {
        return Some(format!("The conditions have more than {MAX_NODES} JsonLogic nodes."));
    }

    entries.iter().find_map(|(key, value)| match key {
        Key::Int(_) => node_error(value, depth + 1, nodes),
        Key::Str(operator) if !SUPPORTED_OPERATORS.contains(&operator.as_str()) => Some(format!(
            "Unsupported JsonLogic operator \"{operator}\". Supported operators: {}.",
            SUPPORTED_OPERATORS.join(", ")
        )),
        Key::Str(operator) if operator == "var" => variable_error(value),
        Key::Str(_) => node_error(value, depth + 1, nodes),
    })
}

/// A `var` argument is either the name or a `[name, default]` pair whose default is a plain value:
/// JsonLogic evaluates one that is an expression, which would let any operator past the list.
fn variable_error(value: &LooseValue) -> Option<String> {
    let name = match value {
        LooseValue::Array(entries) => entry(entries, 0).cloned().unwrap_or(LooseValue::Null),
        other => other.clone(),
    };

    if !matches!(&name, LooseValue::Str(name) if SUPPORTED_VARIABLES.contains(&name.as_str())) {
        return Some(format!(
            "Unknown rule variable {}. Supported variables: {}.",
            json_encoding::encode(&to_json(&name)),
            SUPPORTED_VARIABLES.join(", ")
        ));
    }

    if let LooseValue::Array(entries) = value
        && (!is_list(entries) || entries.len() > 2 || matches!(entry(entries, 1), Some(LooseValue::Array(_))))
    {
        return Some("A variable default must be a plain value (text, a number, a boolean or null).".to_owned());
    }

    None
}

fn entry(entries: &[(Key, LooseValue)], index: i64) -> Option<&LooseValue> {
    entries
        .iter()
        .find(|(key, _)| *key == Key::Int(index))
        .map(|(_, value)| value)
}

/// `array_is_list`.
fn is_list(entries: &[(Key, LooseValue)]) -> bool {
    (0_i64..).zip(entries).all(|(index, (key, _))| *key == Key::Int(index))
}

/// `RuleConditions::decoded($rules_json) ?: (object) []` as a response writes it: conditions the web
/// form stored double-encoded come out of their JSON string, and a rule with none (or with
/// anything but an object or a list) shows `{}`.
#[must_use]
pub fn shown(stored: &Value) -> Value {
    let decoded = match stored {
        Value::String(text) => serde_json::from_str(text).unwrap_or(Value::Null),
        other => other.clone(),
    };

    match LooseValue::from(&decoded) {
        LooseValue::Array(entries) if !entries.is_empty() => to_json(&LooseValue::Array(entries)),
        _ => Value::Object(serde_json::Map::new()),
    }
}

/// The PHP value back as JSON, as `json_encode` writes it: a list as a list, any other array as an
/// object, a whole float without its fraction.
fn to_json(value: &LooseValue) -> Value {
    match value {
        LooseValue::Null => Value::Null,
        LooseValue::Bool(flag) => Value::Bool(*flag),
        LooseValue::Int(int) => Value::from(*int),
        LooseValue::Float(float) => money::json_float(*float),
        LooseValue::Str(text) => Value::String(text.clone()),
        LooseValue::Array(entries) if is_list(entries) => {
            Value::Array(entries.iter().map(|(_, item)| to_json(item)).collect())
        }
        LooseValue::Array(entries) => Value::Object(
            entries
                .iter()
                .map(|(key, item)| {
                    let key = match key {
                        Key::Int(int) => int.to_string(),
                        Key::Str(text) => text.clone(),
                    };
                    (key, to_json(item))
                })
                .collect(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn negated(levels: usize) -> Value {
        (0..levels).fold(
            json!({ "in": ["mercadona", { "var": "description" }] }),
            |inner, _| json!({ "!": inner }),
        )
    }

    fn many(count: usize) -> Value {
        json!({ "or": (1..=count).map(|index| json!({ "in": [format!("shop {index}"), { "var": "description" }] })).collect::<Vec<_>>() })
    }

    #[test]
    fn accepts_what_the_builder_makes() {
        for conditions in [
            json!({ "and": [{ "in": ["mercadona", { "var": "description" }] }, { "<": [{ "var": "amount" }, 0] }] }),
            json!({ "==": [{ "var": ["creditor_name", null] }, null] }),
            json!({ "in": ["x", { "var": ["description", ""] }] }),
            negated(15),
            many(100),
        ] {
            assert_eq!(error(&conditions, "conditions"), None, "{conditions}");
        }
    }

    #[test]
    fn shows_stored_conditions_as_decoded_arrays() {
        let grocery = json!({ "in": ["grocery", { "var": "description" }] });
        assert_eq!(shown(&grocery), grocery);
        assert_eq!(shown(&Value::String(grocery.to_string())), grocery);
        assert_eq!(shown(&json!([])), json!({}));
        assert_eq!(shown(&json!("")), json!({}));
        assert_eq!(shown(&json!({ "0": "a", "1": 2.0 })), json!(["a", 2]));
    }

    #[test]
    fn refuses_what_would_never_match() {
        let not_an_object = "conditions must be a non-empty JsonLogic object.";
        let default = "A variable default must be a plain value (text, a number, a boolean or null).";
        for (conditions, message) in [
            (json!("{\"in\":[]}"), not_an_object),
            (json!([{ "in": ["x", { "var": "description" }] }]), not_an_object),
            (json!({}), not_an_object),
            (json!({ "0": { "in": ["x", { "var": "description" }] } }), not_an_object),
            (
                json!({ "regex": ["x", { "var": "description" }] }),
                "Unsupported JsonLogic operator \"regex\". Supported operators: and, or, !, ==, !=, >, >=, <, <=, in, var.",
            ),
            (
                json!({ "in": ["x", { "var": "merchant/é" }] }),
                "Unknown rule variable \"merchant\\/\\u00e9\". Supported variables: description, notes, creditor_name, debtor_name, account_name, bank_name, category, transaction_date, amount.",
            ),
            (
                json!({ "in": ["x", { "var": ["description", { "log": "x" }] }] }),
                default,
            ),
            (json!({ "in": ["x", { "var": ["description", "a", "b"] }] }), default),
            (negated(25), "The conditions nest more than 20 levels deep."),
            (many(200), "The conditions have more than 500 JsonLogic nodes."),
        ] {
            assert_eq!(
                error(&conditions, "conditions").as_deref(),
                Some(message),
                "{conditions}"
            );
        }
    }
}
