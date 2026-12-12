//! The input of a `/api/v1` write, validated the way the PHP form requests validate it.
//!
//! The API answers a client that may send anything, and its `422` bodies are part of the
//! contract: which fields fail, with which message, in which order, plus a refusal for every field
//! the endpoint doesn't take (`AddsRefusals::unknownFieldRefusals`). Typed input structs can't
//! say "must be a string" for a number or keep Laravel's rule order, so these endpoints read the
//! raw input and check it with [`Validator`], a small port of `Illuminate\Validation\Validator`
//! for the rules they use.

use indexmap::IndexMap;
use laravel::prelude::*;
use laravel::validation::InvalidInput;
use serde_json::Value;

/// The request's input as PHP's `$request->all()` sees it: the body's fields, then the query
/// string's, a body field winning over a query parameter of the same name.
pub struct ApiInput {
    fields: IndexMap<String, Value>,
}

impl ApiInput {
    /// Reads the body (JSON or form) and the query string.
    ///
    /// # Errors
    ///
    /// Fails when the body can't be read.
    pub async fn read(request: &mut Request) -> laravel::Result<Self> {
        request.load_input().await?;
        let body: IndexMap<String, Value> = request.parse()?;
        let body_order: Vec<String> = request
            .content()
            .and_then(|bytes| serde_json::from_slice::<IndexMap<String, Value>>(bytes).ok())
            .map(|body| body.into_keys().collect())
            .unwrap_or_default();

        let mut fields = IndexMap::with_capacity(body.len());
        for key in body_order.iter().chain(body.keys()) {
            if let Some(value) = body.get(key)
                && !fields.contains_key(key)
            {
                fields.insert(key.clone(), value.clone());
            }
        }
        for (key, value) in Self::query(request).fields {
            fields.entry(key).or_insert(value);
        }

        Ok(Self { fields })
    }

    /// The query string alone (`$request->query()`), for a request whose body is never read.
    #[must_use]
    pub fn query(request: &Request) -> Self {
        Self {
            fields: parse_query(request.uri().query().unwrap_or_default()),
        }
    }

    #[must_use]
    pub fn get(&self, field: &str) -> Option<&Value> {
        self.fields.get(field)
    }

    #[must_use]
    pub fn has(&self, field: &str) -> bool {
        self.fields.contains_key(field)
    }

    /// The field's value when it holds text: what the PHP writers cast with `(string)`.
    #[must_use]
    pub fn text(&self, field: &str) -> Option<&str> {
        self.get(field).and_then(Value::as_str)
    }

    /// `$request->string('space')`: the space the request names, empty for the personal one.
    #[must_use]
    pub fn space(&self) -> String {
        self.get("space").map(php_string).unwrap_or_default()
    }

    /// The names of the fields sent, in order (`sentFields`).
    fn sent_fields(&self) -> impl Iterator<Item = &str> {
        self.fields.keys().map(String::as_str)
    }
}

/// PHP's `parse_str` of a query string, as the `TrimStrings` and `ConvertEmptyStringsToNull`
/// middleware leave it: `+` is a space, a later key wins, `key[]` collects a list.
fn parse_query(query: &str) -> IndexMap<String, Value> {
    let mut fields: IndexMap<String, Value> = IndexMap::new();
    for pair in query.split('&').filter(|pair| !pair.is_empty()) {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        let (key, value) = (percent_decode(key), percent_decode(value));
        let value = match value.trim() {
            "" => Value::Null,
            trimmed => Value::String(trimmed.to_owned()),
        };

        match key.strip_suffix("[]") {
            Some(list) => match fields
                .entry(list.to_owned())
                .or_insert_with(|| Value::Array(Vec::new()))
            {
                Value::Array(items) => items.push(value),
                other => *other = Value::Array(vec![value]),
            },
            None => {
                fields.insert(key, value);
            }
        }
    }

    fields
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'+' => decoded.push(b' '),
            b'%' if index + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[index + 1..=index + 2]).ok();
                match hex.and_then(|hex| u8::from_str_radix(hex, 16).ok()) {
                    Some(byte) => {
                        decoded.push(byte);
                        index += 2;
                    }
                    None => decoded.push(b'%'),
                }
            }
            byte => decoded.push(byte),
        }
        index += 1;
    }

    String::from_utf8_lossy(&decoded).into_owned()
}

/// PHP's `(int)` of a value the `integer` rule let through.
#[must_use]
pub fn int_value(value: &Value) -> i64 {
    match value {
        Value::Bool(flag) => i64::from(*flag),
        Value::Number(number) => number
            .as_i64()
            .unwrap_or_else(|| number.as_f64().unwrap_or_default() as i64),
        _ => crate::rules::php_int(&php_string(value)).unwrap_or_default(),
    }
}

/// PHP's `(string)` of a scalar.
#[must_use]
pub fn php_string(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Number(number) => number.to_string(),
        Value::Bool(true) => "1".to_owned(),
        Value::Bool(false) | Value::Null | Value::Array(_) | Value::Object(_) => String::new(),
    }
}

/// One rule of a field, as the PHP form requests write them.
pub enum Rule<'a> {
    /// Present and not empty. Implicit: runs on a missing or empty field.
    Required,
    /// Validate the field only when the request sends it.
    Sometimes,
    /// Skip the field's other rules when it is `null`.
    Nullable,
    /// Stop at the field's first failure.
    Bail,
    String,
    Integer,
    Boolean,
    /// `max:n`: characters of text, the value of a number (on an `integer` field), items of a list.
    Max(i64),
    /// `min:n`, sized as [`Rule::Max`].
    Min(i64),
    /// `Rule::in` and `Rule::enum` of a string-backed enum: "The selected … is invalid."
    OneOf(&'a [&'a str]),
    /// A closure rule: the message (`:attribute` included) when the value fails.
    Check(&'a dyn Fn(&Value) -> Option<String>),
}

impl Rule<'_> {
    const fn is_implicit(&self) -> bool {
        matches!(self, Self::Required)
    }
}

/// Collects a request's errors in Laravel's order: each field's failures in its rules' order,
/// then the errors the request's `after` hooks add.
pub struct Validator<'a> {
    input: &'a ApiInput,
    known: Vec<&'a str>,
    errors: IndexMap<String, Vec<String>>,
}

impl<'a> Validator<'a> {
    #[must_use]
    pub fn new(input: &'a ApiInput) -> Self {
        Self {
            input,
            known: vec!["space"],
            errors: IndexMap::new(),
        }
    }

    /// Validates one field with its rules, as `Validator::validateAttribute` does for each.
    pub fn field(&mut self, field: &'a str, rules: &[Rule<'_>]) -> &mut Self {
        self.known.push(field);
        let value = self.input.get(field);
        let present = value.is_some();
        let bail = rules.iter().any(|rule| matches!(rule, Rule::Bail));
        let sometimes = rules.iter().any(|rule| matches!(rule, Rule::Sometimes));
        let nullable = rules.iter().any(|rule| matches!(rule, Rule::Nullable));
        let numeric = rules.iter().any(|rule| matches!(rule, Rule::Integer));

        if sometimes && !present {
            return self;
        }

        for rule in rules {
            let implicit = rule.is_implicit();
            if !implicit && (!present || (nullable && value.is_some_and(Value::is_null))) {
                continue;
            }

            if let Some(message) = failure(rule, field, value, numeric) {
                self.errors.entry(field.to_owned()).or_default().push(message);
                if bail || implicit {
                    break;
                }
            }
        }

        self
    }

    /// Adds an error the way an `after` hook does: appended to the field's own messages.
    pub fn add(&mut self, field: impl Into<String>, message: impl Into<String>) -> &mut Self {
        self.errors.entry(field.into()).or_default().push(message.into());
        self
    }

    /// `unknownFieldRefusals`: every field the endpoint doesn't take, `space` aside.
    pub fn refuse_unknown_fields(&mut self) -> &mut Self {
        let unknown: Vec<String> = self
            .input
            .sent_fields()
            .filter(|field| !self.known.contains(field))
            .map(str::to_owned)
            .collect();
        for field in unknown {
            let message = format!("This endpoint does not take a {field} field.");
            self.add(field, message);
        }

        self
    }

    /// The `422` when anything failed.
    ///
    /// # Errors
    ///
    /// Fails with the collected errors.
    pub fn finish(&mut self) -> laravel::Result<()> {
        if self.errors.is_empty() {
            return Ok(());
        }

        let mut invalid = InvalidInput::new();
        for (field, messages) in std::mem::take(&mut self.errors) {
            for message in messages {
                invalid.add(field.clone(), message);
            }
        }

        Err(invalid.into())
    }
}

/// The message a rule fails a value with, or `None` when it passes.
fn failure(rule: &Rule<'_>, field: &str, value: Option<&Value>, numeric: bool) -> Option<String> {
    let attribute = field.replace('_', " ");
    let value = value.unwrap_or(&Value::Null);

    match rule {
        Rule::Required => is_empty(value).then(|| format!("The {attribute} field is required.")),
        Rule::Sometimes | Rule::Nullable | Rule::Bail => None,
        Rule::String => (!value.is_string()).then(|| format!("The {attribute} field must be a string.")),
        Rule::Integer => (!is_integer(value)).then(|| format!("The {attribute} field must be an integer.")),
        Rule::Boolean => (!is_boolean(value)).then(|| format!("The {attribute} field must be true or false.")),
        Rule::Max(max) => {
            let (size, unit) = size(value, numeric);
            (size > *max as f64).then(|| match unit {
                Unit::Characters => format!("The {attribute} field must not be greater than {max} characters."),
                Unit::Number => format!("The {attribute} field must not be greater than {max}."),
                Unit::Items => format!("The {attribute} field must not have more than {max} items."),
            })
        }
        Rule::Min(min) => {
            let (size, unit) = size(value, numeric);
            (size < *min as f64).then(|| match unit {
                Unit::Characters => format!("The {attribute} field must be at least {min} characters."),
                Unit::Number => format!("The {attribute} field must be at least {min}."),
                Unit::Items => format!("The {attribute} field must have at least {min} items."),
            })
        }
        Rule::OneOf(choices) => {
            let fits = matches!(value, Value::String(_) | Value::Number(_) | Value::Bool(_))
                && choices.contains(&php_string(value).as_str());
            (!fits).then(|| format!("The selected {attribute} is invalid."))
        }
        Rule::Check(check) => check(value).map(|message| message.replace(":attribute", &attribute)),
    }
}

/// `validateRequired`: `null`, blank text and an empty list fail; `0` and `false` pass.
pub(super) fn is_empty(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::String(text) => text.trim().is_empty(),
        Value::Array(items) => items.is_empty(),
        Value::Object(fields) => fields.is_empty(),
        Value::Number(_) | Value::Bool(_) => false,
    }
}

/// `filter_var($value, FILTER_VALIDATE_INT) !== false`.
fn is_integer(value: &Value) -> bool {
    match value {
        Value::Bool(flag) => *flag,
        Value::Number(number) => number.is_i64() || number.as_f64().is_some_and(|float| float.fract() == 0.0),
        Value::String(text) => crate::rules::php_int(text).is_some(),
        Value::Null | Value::Array(_) | Value::Object(_) => false,
    }
}

/// `validateBoolean`: `true`, `false`, `0`, `1`, `"0"` and `"1"`.
fn is_boolean(value: &Value) -> bool {
    match value {
        Value::Bool(_) => true,
        Value::Number(number) => number.as_i64().is_some_and(|number| number == 0 || number == 1),
        Value::String(text) => text == "0" || text == "1",
        Value::Null | Value::Array(_) | Value::Object(_) => false,
    }
}

/// The number `is_numeric` sees in a value: a JSON number or numeric text, not a boolean.
fn php_numeric(value: &Value) -> Option<f64> {
    match value {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => text.trim().parse::<f64>().ok().filter(|number| number.is_finite()),
        Value::Null | Value::Bool(_) | Value::Array(_) | Value::Object(_) => None,
    }
}

enum Unit {
    Characters,
    Number,
    Items,
}

/// `getSize` and, for the message, `getAttributeType`: the type follows the rules first (an
/// `integer` field reads as a number even when its value isn't one), then the value.
fn size(value: &Value, numeric: bool) -> (f64, Unit) {
    let size = match value {
        _ if numeric && let Some(number) = php_numeric(value) => number,
        Value::Array(items) => items.len() as f64,
        Value::Object(fields) => fields.len() as f64,
        _ => php_string(value).chars().count() as f64,
    };
    let unit = match value {
        _ if numeric => Unit::Number,
        Value::Array(_) | Value::Object(_) => Unit::Items,
        _ => Unit::Characters,
    };

    (size, unit)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn the_size_message_follows_the_rules_before_the_value() {
        let limit = |value: Value| failure(&Rule::Min(1), "limit", Some(&value), true);

        assert_eq!(
            limit(Value::Null).as_deref(),
            Some("The limit field must be at least 1.")
        );
        assert_eq!(
            limit(json!("0")).as_deref(),
            Some("The limit field must be at least 1.")
        );
        assert_eq!(limit(json!([])).as_deref(), Some("The limit field must be at least 1."));
        assert_eq!(
            failure(&Rule::Min(2), "name", Some(&json!("a")), false).as_deref(),
            Some("The name field must be at least 2 characters.")
        );
    }

    #[test]
    fn integers_are_what_filter_var_accepts() {
        for accepted in [
            json!(5),
            json!(-5),
            json!("5"),
            json!("-0"),
            json!(" 7 "),
            json!(true),
            json!(5.0),
        ] {
            assert!(is_integer(&accepted), "{accepted}");
        }
        for refused in [
            json!(5.5),
            json!("05"),
            json!("5a"),
            json!(""),
            json!(false),
            json!(null),
            json!([1]),
        ] {
            assert!(!is_integer(&refused), "{refused}");
        }
    }

    #[test]
    fn booleans_are_what_laravel_accepts() {
        for accepted in [json!(true), json!(false), json!(0), json!(1), json!("0"), json!("1")] {
            assert!(is_boolean(&accepted), "{accepted}");
        }
        for refused in [json!("true"), json!(2), json!(null), json!("yes")] {
            assert!(!is_boolean(&refused), "{refused}");
        }
    }
}
