//! Validation rules shared by several forms, ported from `app/Rules`.

use laravel::numeric::Decimal;
use laravel::time::Timestamp;
use laravel::time::civil::{Date, DateTime};
use laravel::validation::{Field, InvalidInput, Message, Rule, RuleError, ValidationRule};
use serde_json::{Map, Value};

use crate::support::money::php_float_string;

const MIN_YEAR: i16 = 1900;
const MAX_YEAR: i16 = 9999;

/// Laravel's `date` rule and `App\Rules\StorableDate` together: a calendar day, written as
/// `Y-m-d` or as a date-time starting with one, in a year a MySQL `DATE` column stores and a person
/// can mean (1900 to 9999).
///
/// Partial: PHP's `date` takes anything `strtotime` reads (`tomorrow`, `10 September 2026`…),
/// which is refused here.
pub struct StorableDate;

impl ValidationRule for StorableDate {
    async fn validate(&self, field: &Field<'_>) -> Result<(), RuleError> {
        let Some(value) = field.value.and_then(|value| value.as_str()) else {
            return Err(field.reject("The :attribute field must be a valid date."));
        };
        let Some(date) = parse_day(value) else {
            return Err(field.reject("The :attribute field must be a valid date."));
        };

        if !(MIN_YEAR..=MAX_YEAR).contains(&date.year()) {
            return Err(field.reject(
                Message::new("The :attribute must be a date between :min and :max.")
                    .with("min", MIN_YEAR.to_string())
                    .with("max", MAX_YEAR.to_string()),
            ));
        }

        Ok(())
    }
}

/// The rules of a transaction's share (`ValidatesTransactionShare`): `numeric`, `between:0,100` and
/// `decimal:0,2`. Laravel runs them all, so one value may fail several.
#[derive(Clone, Copy)]
pub enum TransactionShare {
    Numeric,
    Between,
    Decimals,
}

impl TransactionShare {
    pub const ALL: [Self; 3] = [Self::Numeric, Self::Between, Self::Decimals];

    /// The message `value` fails this rule with; `null` resets the share and passes (`nullable`).
    #[must_use]
    pub fn refusal(self, value: &Value) -> Option<&'static str> {
        if value.is_null() {
            return None;
        }
        let number = share_number(value);

        match self {
            Self::Numeric => number.is_none().then_some("The :attribute field must be a number."),
            Self::Between => {
                #[allow(clippy::cast_precision_loss, reason = "a length far below 2^52")]
                let size = number.unwrap_or_else(|| match value {
                    // What isn't a number is sized as text or a list.
                    Value::String(text) => text.chars().count() as f64,
                    Value::Array(items) => items.len() as f64,
                    Value::Object(fields) => fields.len() as f64,
                    _ => 0.0,
                });
                (!(0.0..=100.0).contains(&size)).then_some("The :attribute field must be between 0 and 100.")
            }
            Self::Decimals => (number.is_none() || !has_two_decimals_at_most(value))
                .then_some("The :attribute field must have 0-2 decimal places."),
        }
    }

    /// The share a value that passed every rule sets; `None` inherits the account's.
    #[must_use]
    pub fn read(value: &Value) -> Option<Decimal> {
        share_number(value).and_then(|share| format!("{share:.2}").parse().ok())
    }
}

fn share_number(value: &Value) -> Option<f64> {
    match value {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => php_numeric(text),
        _ => None,
    }
}

/// `^[+-]?\d*\.?(\d*)$` with at most two digits after the point, so `1e1` fails it.
fn has_two_decimals_at_most(value: &Value) -> bool {
    let written = match value {
        Value::Number(number) => php_float_string(number.as_f64().unwrap_or_default()),
        Value::String(text) => text.clone(),
        _ => return false,
    };
    let unsigned = written.strip_prefix(['+', '-']).unwrap_or(&written);
    let (whole, fraction) = unsigned.split_once('.').unwrap_or((unsigned, ""));

    fraction.len() <= 2 && whole.bytes().chain(fraction.bytes()).all(|byte| byte.is_ascii_digit())
}

impl ValidationRule for TransactionShare {
    async fn validate(&self, field: &Field<'_>) -> Result<(), RuleError> {
        let Some(value) = field.value else {
            return Ok(());
        };
        // What isn't JSON (a file) is no number either.
        let value = value.deserialize::<Value>().unwrap_or(Value::Bool(true));

        self.refusal(&value)
            .map_or(Ok(()), |message| Err(field.reject(message)))
    }
}

/// `after_or_equal:1900-01-01`, the floor on a purchase or loan start date: an ancient year would
/// draw a balance history centuries long.
pub struct NotBefore1900;

impl ValidationRule for NotBefore1900 {
    async fn validate(&self, field: &Field<'_>) -> Result<(), RuleError> {
        let day = field.value.and_then(|value| value.as_str()).and_then(parse_day);
        if day.is_some_and(|day| day.year() < MIN_YEAR) {
            return Err(field.reject("The :attribute field must be a date after or equal to 1900-01-01."));
        }

        Ok(())
    }
}

/// The day a date or date-time is on, as written: `2026-01-05` and `2026-01-05T10:00:00` are both
/// the 5th of January, whatever the time's offset. A time that isn't one refuses the whole value.
pub fn parse_day(value: &str) -> Option<Date> {
    let value = value.trim();
    let (day, rest) = value.split_at_checked(10).unwrap_or((value, ""));
    let valid_time = rest.is_empty() || value.parse::<DateTime>().is_ok() || value.parse::<Timestamp>().is_ok();
    if !valid_time {
        return None;
    }

    day.parse().ok()
}

/// A `Y-m-d` written exactly so that reads back the same: `2026-02-31` is no day.
pub fn strict_day(text: &str) -> Option<Date> {
    let shaped = text.len() == 10
        && text.bytes().enumerate().all(|(index, byte)| {
            if matches!(index, 4 | 7) {
                byte == b'-'
            } else {
                byte.is_ascii_digit()
            }
        });

    shaped.then(|| text.parse().ok()).flatten()
}

/// `$request->boolean()`: PHP's `FILTER_VALIDATE_BOOLEAN`, which says yes to `1`, `true`, `on`
/// and `yes` in any case, once the whitespace around it is trimmed.
pub fn php_boolean(value: &str) -> bool {
    let value = value.trim();

    ["1", "true", "on", "yes"]
        .iter()
        .any(|truthy| value.eq_ignore_ascii_case(truthy))
}

/// Laravel's rules applied by hand to a decoded value, for input whose types PHP is lenient about
/// (an amount sent as `"12000"` is an integer to it). Each check adds Laravel's message for the
/// first rule the value fails, and gives back the value when it passes them all.
#[derive(Default)]
pub struct RawInput {
    errors: InvalidInput,
    verbatim_names: bool,
}

impl RawInput {
    /// Checks of fields named in full with their list keys (`suggestions.0.ids`), which Laravel's
    /// messages write as is, as it writes every field a `*` rule expanded to.
    #[must_use]
    pub fn naming_fields_as_written() -> Self {
        Self {
            verbatim_names: true,
            ..Self::default()
        }
    }

    /// The field as a message names it.
    fn name(&self, field: &str) -> String {
        if self.verbatim_names {
            field.to_owned()
        } else {
            attribute(field)
        }
    }

    /// `required|string|size:3`.
    pub fn currency_code<'a>(&mut self, field: &str, value: Option<&'a Value>) -> Option<&'a str> {
        self.sized_text(field, value, 3)
    }

    /// `required|string|size:N`.
    pub fn sized_text<'a>(&mut self, field: &str, value: Option<&'a Value>, size: usize) -> Option<&'a str> {
        let value = self.required(field, value)?;
        let text = value.as_str().map(str::trim);
        if text.is_none() {
            self.errors
                .add(field, format!("The {} field must be a string.", self.name(field)));
        }
        // Without `bail`, Laravel still sizes a value that isn't a string: by its digits, or by
        // how many items a list holds.
        let measured = match value {
            Value::String(_) => text.map_or(0, |text| text.chars().count()),
            Value::Number(number) => number.to_string().chars().count(),
            Value::Array(items) => items.len(),
            Value::Object(entries) => entries.len(),
            Value::Bool(true) => 1,
            Value::Bool(false) | Value::Null => 0,
        };
        if measured != size {
            self.errors.add(
                field,
                format!("The {} field must be {size} characters.", self.name(field)),
            );
            return None;
        }

        text
    }

    /// `required|integer`: what `filter_var(…, FILTER_VALIDATE_INT)` accepts.
    pub fn integer(&mut self, field: &str, value: Option<&Value>) -> Option<i64> {
        let value = self.required(field, value)?;
        let integer = match value {
            Value::Number(number) => number.as_i64().or_else(|| {
                number
                    .as_f64()
                    .map(|float| float.to_string())
                    .and_then(|text| php_int(&text))
            }),
            Value::String(text) => php_int(text),
            Value::Bool(true) => Some(1),
            _ => None,
        };
        if integer.is_none() {
            self.errors
                .add(field, format!("The {} field must be an integer.", self.name(field)));
        }

        integer
    }

    /// `required|numeric`: a number, or text PHP's `is_numeric()` reads as one.
    pub fn numeric(&mut self, field: &str, value: Option<&Value>) -> Option<f64> {
        let value = self.required(field, value)?;
        let number = match value {
            Value::Number(number) => number.as_f64(),
            Value::String(text) => php_numeric(text),
            _ => None,
        };
        if number.is_none() {
            self.errors
                .add(field, format!("The {} field must be a number.", self.name(field)));
        }

        number
    }

    /// `required|date_format:Y-m-d`: a real day, written exactly so.
    pub fn day(&mut self, field: &str, value: Option<&Value>) -> Option<Date> {
        let value = self.required(field, value)?;
        let day = value.as_str().map(str::trim).and_then(strict_day);
        if day.is_none() {
            self.errors.add(
                field,
                format!("The {} field must match the format Y-m-d.", self.name(field)),
            );
        }

        day
    }

    /// `App\Rules\StorableDate` on a value already known to be present: a day in a year a MySQL
    /// `DATE` stores and a person can mean.
    pub fn storable_date(&mut self, field: &str, value: &Value) -> Option<Date> {
        let Some(day) = value.as_str().and_then(parse_day) else {
            self.errors
                .add(field, format!("The {} field must be a valid date.", self.name(field)));
            return None;
        };
        if !(MIN_YEAR..=MAX_YEAR).contains(&day.year()) {
            let message = crate::http::handlers::translate("The :attribute must be a date between :min and :max.")
                .replace(":attribute", &self.name(field))
                .replace(":min", &MIN_YEAR.to_string())
                .replace(":max", &MAX_YEAR.to_string());
            self.errors.add(field, message);
            return None;
        }

        Some(day)
    }

    /// `required|date`: a day, as [`parse_day`] reads one.
    ///
    /// Partial: PHP's `date` takes anything `strtotime` reads (`tomorrow`, `10 September 2026`…),
    /// which is refused here, and `Carbon::parse()` keeps a time of day this reads as midnight.
    pub fn date(&mut self, field: &str, value: Option<&Value>) -> Option<Date> {
        let value = self.required(field, value)?;
        let day = value.as_str().and_then(parse_day);
        if day.is_none() {
            self.errors
                .add(field, format!("The {} field must be a valid date.", self.name(field)));
        }

        day
    }

    /// `max:N` on a list.
    pub fn max_items(&mut self, field: &str, count: usize, max: usize) {
        if count > max {
            self.errors.add(
                field,
                format!("The {} field must not have more than {max} items.", self.name(field)),
            );
        }
    }

    /// `required`: not missing, `null`, blank or an empty list.
    pub fn required<'a>(&mut self, field: &str, value: Option<&'a Value>) -> Option<&'a Value> {
        let present = value.filter(|value| match value {
            Value::Null => false,
            Value::String(text) => !text.trim().is_empty(),
            Value::Array(items) => !items.is_empty(),
            Value::Object(entries) => !entries.is_empty(),
            Value::Bool(_) | Value::Number(_) => true,
        });
        if present.is_none() {
            self.errors
                .add(field, format!("The {} field is required.", self.name(field)));
        }

        present
    }

    /// `string|max:N`, on a value already known to be present: the text, or `None` with the error.
    pub fn text<'a>(&mut self, field: &str, value: &'a Value, max: usize) -> Option<&'a str> {
        let Some(text) = value.as_str() else {
            self.errors
                .add(field, format!("The {} field must be a string.", self.name(field)));
            return None;
        };
        if text.chars().count() > max {
            self.errors.add(
                field,
                format!(
                    "The {} field must not be greater than {max} characters.",
                    self.name(field)
                ),
            );
            return None;
        }

        Some(text)
    }

    /// `boolean`: `true`, `false`, `0`, `1`, `"0"` or `"1"`.
    pub fn boolean(&mut self, field: &str, value: &Value) -> Option<bool> {
        let boolean = match value {
            Value::Bool(boolean) => Some(*boolean),
            Value::Number(number) => number.as_i64().filter(|n| *n == 0 || *n == 1).map(|n| n == 1),
            Value::String(text) if text == "0" || text == "1" => Some(text == "1"),
            _ => None,
        };
        if boolean.is_none() {
            self.errors
                .add(field, format!("The {} field must be true or false.", self.name(field)));
        }

        boolean
    }

    /// `in:…` or `Rule::enum`: one of the choices, compared as text.
    pub fn one_of<'a>(&mut self, field: &str, value: &'a Value, choices: &[&str]) -> Option<&'a str> {
        let choice = value.as_str().filter(|text| choices.contains(text));
        if choice.is_none() {
            self.errors
                .add(field, format!("The selected {} is invalid.", self.name(field)));
        }

        choice
    }

    /// Whether no check has failed yet.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        self.errors.is_empty()
    }

    /// The errors the checks added.
    #[must_use]
    pub fn into_errors(self) -> InvalidInput {
        self.errors
    }

    /// Adds an error a check of the caller's found.
    pub fn reject(&mut self, field: &str, message: &str) {
        self.errors.add(field, message);
    }

    /// The values the checks gave back, once every check passed.
    ///
    /// # Errors
    ///
    /// Fails, as a `422`, when any check failed.
    pub fn validated<T>(self, checked: Option<T>) -> Result<T, InvalidInput> {
        match checked {
            Some(checked) if self.errors.is_empty() => Ok(checked),
            _ => Err(self.errors),
        }
    }
}

/// A PHP array's entries: a list's or an object's, none for anything else.
#[must_use]
pub fn php_entries(value: Option<&Value>) -> Vec<(String, &Value)> {
    match value {
        Some(Value::Array(values)) => values
            .iter()
            .enumerate()
            .map(|(index, value)| (index.to_string(), value))
            .collect(),
        Some(Value::Object(values)) => values.iter().map(|(key, value)| (key.clone(), value)).collect(),
        _ => Vec::new(),
    }
}

/// `max:<n>` on a field read untyped: fails with PHP's message when the value, measured as
/// [`laravel_size`] does, is over `max`, where `Rule::max_length` would refuse anything but text.
pub struct TooLarge(Message);

impl TooLarge {
    /// The rule to add when `value` is over `max`, none otherwise.
    #[must_use]
    pub fn check(value: Option<&Value>, max: usize) -> Option<Rule> {
        let value = value.filter(|value| laravel_size(value) > max)?;
        let unit = if value.is_array() {
            "have more than :max items"
        } else {
            "be greater than :max characters"
        };

        Some(Rule::custom(Self(
            Message::new(format!("The :attribute field must not {unit}.")).with("max", max.to_string()),
        )))
    }
}

impl ValidationRule for TooLarge {
    async fn validate(&self, field: &Field<'_>) -> Result<(), RuleError> {
        Err(field.reject(self.0.clone()))
    }
}

/// What Laravel's `max` measures: a list's items, else the length of the value as text.
#[must_use]
pub fn laravel_size(value: &Value) -> usize {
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
#[must_use]
pub fn php_loosely_equal(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Bool(_), _) | (_, Value::Bool(_)) => php_truthy(left) == php_truthy(right),
        (Value::Null, Value::Null) => true,
        (Value::Null, Value::String(text)) | (Value::String(text), Value::Null) => text.is_empty(),
        (Value::Null, other) | (other, Value::Null) => !php_truthy(other),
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
fn php_truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(boolean) => *boolean,
        Value::Number(number) => number.as_f64().is_some_and(|number| number != 0.0),
        Value::String(text) => !text.is_empty() && text != "0",
        Value::Array(items) => !items.is_empty(),
        Value::Object(entries) => !entries.is_empty(),
    }
}

/// `$request->filled()`, which is what `required` asks of a value: not missing, null, blank or an
/// empty list.
#[must_use]
pub fn filled(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::String(text)) => !text.trim().is_empty(),
        Some(Value::Array(items)) => !items.is_empty(),
        Some(Value::Object(entries)) => !entries.is_empty(),
        Some(_) => true,
    }
}

/// [`trimmed_input`] over a decoded body's fields.
#[must_use]
pub fn trimmed_object(input: Map<String, Value>) -> Map<String, Value> {
    input
        .into_iter()
        .map(|(field, value)| (field, trimmed_input(value)))
        .collect()
}

/// A decoded body as the `web` group's `TrimStrings` and `ConvertEmptyStringsToNull` leave it, all
/// the way down: strings trimmed, blank ones `null`.
#[must_use]
pub fn trimmed_input(value: Value) -> Value {
    match value {
        Value::String(text) if text.trim().is_empty() => Value::Null,
        Value::String(text) => Value::String(text.trim().to_owned()),
        Value::Array(items) => Value::Array(items.into_iter().map(trimmed_input).collect()),
        Value::Object(entries) => Value::Object(
            entries
                .into_iter()
                .map(|(key, value)| (key, trimmed_input(value)))
                .collect(),
        ),
        other => other,
    }
}

/// A field's name as Laravel's messages write it (`getDisplayableAttribute`): snake case, with
/// spaces for underscores. `config.columnMapping` is "config.column mapping".
#[must_use]
pub fn attribute(field: &str) -> String {
    let mut name = String::with_capacity(field.len() + 4);
    for (index, char) in field.char_indices() {
        let after_lower = field[..index]
            .chars()
            .last()
            .is_some_and(|previous| previous.is_lowercase() || previous.is_ascii_digit());
        if char.is_uppercase() && after_lower {
            name.push(' ');
        }
        name.extend(char.to_lowercase());
    }

    name.replace('_', " ")
}

/// A UUID as Laravel's `uuid` rule and `Str::isUuid` read one: 8-4-4-4-12 hex digits, nothing
/// else (no braces, no `urn:`, no bare 32 digits).
#[must_use]
pub fn laravel_uuid(text: &str) -> Option<laravel::str::Uuid> {
    let shaped = text.len() == 36
        && text.bytes().enumerate().all(|(index, byte)| match index {
            8 | 13 | 18 | 23 => byte == b'-',
            _ => byte.is_ascii_hexdigit(),
        });

    shaped.then(|| text.parse().ok()).flatten()
}

/// An integer as PHP's `FILTER_VALIDATE_INT` reads one: an optional sign, no leading zero, and
/// within the platform's integer range.
pub fn php_int(text: &str) -> Option<i64> {
    let text = text.trim();
    let digits = text.strip_prefix(['+', '-']).unwrap_or(text);
    let canonical = digits == "0" || (!digits.starts_with('0') && !digits.is_empty());
    if !canonical || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }

    text.strip_prefix('+').unwrap_or(text).parse().ok()
}

/// A string as PHP's `(int)` cast reads it: its leading number, truncated; 0 without one. Unlike
/// [`php_int`], it never rejects: `"06"`, `" 12abc"` and `"1.2e1"` all read as numbers.
#[allow(clippy::cast_possible_truncation, reason = "PHP truncates the float, as `as` does")]
pub fn php_int_cast(text: &str) -> i64 {
    php_float_cast(text) as i64
}

/// A string as PHP's `(float)` cast reads it: its leading number; 0 without one.
pub fn php_float_cast(text: &str) -> f64 {
    static LEADING_NUMBER: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"^[ \t\n\r\x0B\x0C]*[+-]?([0-9]+(\.[0-9]*)?|\.[0-9]+)([eE][+-]?[0-9]+)?").expect("a pattern")
    });

    LEADING_NUMBER
        .find(text)
        .and_then(|number| number.as_str().trim_start().parse::<f64>().ok())
        .unwrap_or_default()
}

/// PHP's `is_numeric()` on a string, and its value: optional whitespace, a sign, digits with an
/// optional fraction (`.5` and `5.` too) and an exponent, then optional whitespace. No hex, no
/// underscores, no `inf` or `nan` (a huge exponent is a number, an infinite one).
#[must_use]
pub fn php_numeric(text: &str) -> Option<f64> {
    const SPACE: [char; 6] = [' ', '\t', '\n', '\r', '\u{b}', '\u{c}'];
    let body = text.trim_matches(SPACE);
    let unsigned = body.strip_prefix(['+', '-']).unwrap_or(body);
    let (mantissa, exponent) = match unsigned.find(['e', 'E']) {
        Some(at) => (&unsigned[..at], Some(&unsigned[at + 1..])),
        None => (unsigned, None),
    };
    let (whole, fraction) = mantissa
        .split_once('.')
        .map_or((mantissa, None), |(whole, fraction)| (whole, Some(fraction)));
    let digits = |part: &str| part.bytes().all(|byte| byte.is_ascii_digit());
    let has_digits = !whole.is_empty() || fraction.is_some_and(|fraction| !fraction.is_empty());
    let exponent_ok = exponent.is_none_or(|exponent| {
        let exponent = exponent.strip_prefix(['+', '-']).unwrap_or(exponent);
        !exponent.is_empty() && digits(exponent)
    });
    if !has_digits || !digits(whole) || !fraction.is_none_or(digits) || !exponent_ok {
        return None;
    }

    body.parse::<f64>().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_php_calls_numeric() {
        for (text, expected) in [
            ("5", Some(5.0)),
            ("-5.5", Some(-5.5)),
            ("+.5", Some(0.5)),
            (".5", Some(0.5)),
            ("5.", Some(5.0)),
            (" 12 ", Some(12.0)),
            ("\t1e3\n", Some(1000.0)),
            ("1E-2", Some(0.01)),
            ("-1.5e+2", Some(-150.0)),
            ("007", Some(7.0)),
            ("1e999", Some(f64::INFINITY)),
        ] {
            assert_eq!(php_numeric(text), expected, "{text:?}");
        }
        for text in [
            "", " ", ".", "-", "+.", "1e", "e5", "1e+", "1.2.3", "0x1A", "1_000", "inf", "-inf", "NaN", "Infinity",
            "1 2", "--1", "+-1", "1,5", "1e5.5", "١٢", "5px",
        ] {
            assert_eq!(php_numeric(text), None, "{text:?}");
        }
    }

    #[test]
    fn reads_a_query_value_as_php_casts_it_to_an_int() {
        assert_eq!(php_int_cast("6"), 6);
        assert_eq!(php_int_cast("06"), 6);
        assert_eq!(php_int_cast(" 12abc"), 12);
        assert_eq!(php_int_cast("3.9"), 3);
        assert_eq!(php_int_cast("1.2e1"), 12);
        assert_eq!(php_int_cast("abc"), 0);
        assert_eq!(php_int_cast(""), 0);
    }

    #[test]
    fn trimmed_input_trims_and_nulls_blank_strings_at_any_depth() {
        let body = serde_json::json!({ "name": " Wise ", "rows": [{ "notes": "  ", "amount": 1 }] });

        assert_eq!(
            trimmed_input(body),
            serde_json::json!({ "name": "Wise", "rows": [{ "notes": null, "amount": 1 }] })
        );
    }

    #[test]
    fn an_integer_is_read_as_php_filters_one() {
        assert_eq!(php_int("12000"), Some(12000));
        assert_eq!(php_int(" -5 "), Some(-5));
        assert_eq!(php_int("+7"), Some(7));
        assert_eq!(php_int("0"), Some(0));
        assert_eq!(php_int("012"), None);
        assert_eq!(php_int("1.5"), None);
        assert_eq!(php_int("ten"), None);
        assert_eq!(php_int("99999999999999999999"), None);
    }

    #[test]
    fn a_code_that_is_not_a_string_is_still_sized() {
        let mut input = RawInput::default();

        assert_eq!(input.currency_code("from", Some(&Value::from(12))), None);
        assert_eq!(input.currency_code("to", Some(&Value::from(123))), None);
        let errors = input.validated(Some(())).unwrap_err();

        assert_eq!(
            errors.errors()["from"],
            [
                "The from field must be a string.",
                "The from field must be 3 characters."
            ]
        );
        assert_eq!(errors.errors()["to"], ["The to field must be a string."]);
    }

    #[test]
    fn a_day_must_be_written_as_y_m_d() {
        let mut input = RawInput::default();

        assert!(input.day("date", Some(&Value::from("2025-11-11"))).is_some());
        assert!(input.day("date", Some(&Value::from("2025-1-11"))).is_none());
        assert!(input.day("date", Some(&Value::from("11/11/2025"))).is_none());
        assert!(input.day("date", Some(&Value::from("2025-02-30"))).is_none());
    }

    #[test]
    fn a_day_is_read_from_a_date_or_a_date_time() {
        assert_eq!(parse_day("2026-01-05").map(|date| date.day()), Some(5));
        assert_eq!(parse_day("2026-01-05T10:00:00").map(|date| date.day()), Some(5));
        assert_eq!(parse_day("2026-01-05 10:00:00").map(|date| date.day()), Some(5));
        assert_eq!(parse_day("2026-02-30"), None);
        assert_eq!(parse_day("not-a-date"), None);
        assert_eq!(parse_day("2026-01-05T10:00:00+01:00").map(|date| date.day()), Some(5));
        assert_eq!(parse_day("2026-01-05T10:00:00Z").map(|date| date.day()), Some(5));
        assert_eq!(parse_day("2026-01-05x"), None);
        assert_eq!(parse_day("2026-01-05T99:99"), None);
    }
}

/// Laravel's `url` rule: `Str::isUrl()`'s pattern (Symfony's `UrlValidator`), with every protocol it
/// knows, ASCII digits as PCRE's `\d` reads them, and case ignored.
pub fn is_url(value: &str) -> bool {
    url_pattern().is_match(value)
}

/// [`is_url`]'s pattern, for a form's `url` rule, as `Rule::from(url_pattern().clone())`.
pub fn url_pattern() -> &'static regex::Regex {
    static PATTERN: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(concat!("(?i)", r#"^(aaa|aaas|about|acap|acct|acd|acr|adiumxtra|adt|afp|afs|aim|amss|android|appdata|apt|ark|attachment|aw|barion|beshare|bitcoin|bitcoincash|blob|bolo|browserext|calculator|callto|cap|cast|casts|chrome|chrome-extension|cid|coap|coap\+tcp|coap\+ws|coaps|coaps\+tcp|coaps\+ws|com-eventbrite-attendee|content|conti|crid|cvs|dab|data|dav|diaspora|dict|did|dis|dlna-playcontainer|dlna-playsingle|dns|dntp|dpp|drm|drop|dtn|dvb|ed2k|elsi|example|facetime|fax|feed|feedready|file|filesystem|finger|first-run-pen-experience|fish|fm|ftp|fuchsia-pkg|geo|gg|git|gizmoproject|go|gopher|graph|gtalk|h323|ham|hcap|hcp|http|https|hxxp|hxxps|hydrazone|iax|icap|icon|im|imap|info|iotdisco|ipn|ipp|ipps|irc|irc6|ircs|iris|iris\.beep|iris\.lwz|iris\.xpc|iris\.xpcs|isostore|itms|jabber|jar|jms|keyparc|lastfm|ldap|ldaps|leaptofrogans|lorawan|lvlt|magnet|mailserver|mailto|maps|market|message|mid|mms|modem|mongodb|moz|ms-access|ms-browser-extension|ms-calculator|ms-drive-to|ms-enrollment|ms-excel|ms-eyecontrolspeech|ms-gamebarservices|ms-gamingoverlay|ms-getoffice|ms-help|ms-infopath|ms-inputapp|ms-lockscreencomponent-config|ms-media-stream-id|ms-mixedrealitycapture|ms-mobileplans|ms-officeapp|ms-people|ms-project|ms-powerpoint|ms-publisher|ms-restoretabcompanion|ms-screenclip|ms-screensketch|ms-search|ms-search-repair|ms-secondary-screen-controller|ms-secondary-screen-setup|ms-settings|ms-settings-airplanemode|ms-settings-bluetooth|ms-settings-camera|ms-settings-cellular|ms-settings-cloudstorage|ms-settings-connectabledevices|ms-settings-displays-topology|ms-settings-emailandaccounts|ms-settings-language|ms-settings-location|ms-settings-lock|ms-settings-nfctransactions|ms-settings-notifications|ms-settings-power|ms-settings-privacy|ms-settings-proximity|ms-settings-screenrotation|ms-settings-wifi|ms-settings-workplace|ms-spd|ms-sttoverlay|ms-transit-to|ms-useractivityset|ms-virtualtouchpad|ms-visio|ms-walk-to|ms-whiteboard|ms-whiteboard-cmd|ms-word|msnim|msrp|msrps|mss|mtqp|mumble|mupdate|mvn|news|nfs|ni|nih|nntp|notes|ocf|oid|onenote|onenote-cmd|opaquelocktoken|openpgp4fpr|pack|palm|paparazzi|payto|pkcs11|platform|pop|pres|prospero|proxy|pwid|psyc|pttp|qb|query|redis|rediss|reload|res|resource|rmi|rsync|rtmfp|rtmp|rtsp|rtsps|rtspu|s3|secondlife|service|session|sftp|sgn|shttp|sieve|simpleledger|sip|sips|skype|smb|sms|smtp|snews|snmp|soap\.beep|soap\.beeps|soldat|spiffe|spotify|ssh|steam|stun|stuns|submit|svn|tag|teamspeak|tel|teliaeid|telnet|tftp|tg|things|thismessage|tip|tn3270|tool|ts3server|turn|turns|tv|udp|unreal|urn|ut2004|v-event|vemmi|ventrilo|videotex|vnc|view-source|wais|webcal|wpid|ws|wss|wtai|wyciwyg|xcon|xcon-userid|xfire|xmlrpc\.beep|xmlrpc\.beeps|xmpp|xri|ymsgr|z39\.50|z39\.50r|z39\.50s)://(((?:[\_\.\pL\pN-]|%[0-9A-Fa-f]{2})+:)?((?:[\_\.\pL\pN-]|%[0-9A-Fa-f]{2})+)@)?((?:(?:(?:[\pL\pN\pS\pM\-\_]+\.)+(?:(?:xn--[a-z0-9-]+)|(?:[\pL\pN\pM]+)))|[a-z0-9\-\_]+)\.?|[0-9]{1,3}\.[0-9]{1,3}\.[0-9]{1,3}\.[0-9]{1,3}|\[(?:(?:(?:(?:(?:(?:(?:[0-9a-f]{1,4})):){6})(?:(?:(?:(?:(?:[0-9a-f]{1,4})):(?:(?:[0-9a-f]{1,4})))|(?:(?:(?:(?:(?:25[0-5]|(?:[1-9]|1[0-9]|2[0-4])?[0-9]))\.){3}(?:(?:25[0-5]|(?:[1-9]|1[0-9]|2[0-4])?[0-9])))))))|(?:(?:::(?:(?:(?:[0-9a-f]{1,4})):){5})(?:(?:(?:(?:(?:[0-9a-f]{1,4})):(?:(?:[0-9a-f]{1,4})))|(?:(?:(?:(?:(?:25[0-5]|(?:[1-9]|1[0-9]|2[0-4])?[0-9]))\.){3}(?:(?:25[0-5]|(?:[1-9]|1[0-9]|2[0-4])?[0-9])))))))|(?:(?:(?:(?:(?:[0-9a-f]{1,4})))?::(?:(?:(?:[0-9a-f]{1,4})):){4})(?:(?:(?:(?:(?:[0-9a-f]{1,4})):(?:(?:[0-9a-f]{1,4})))|(?:(?:(?:(?:(?:25[0-5]|(?:[1-9]|1[0-9]|2[0-4])?[0-9]))\.){3}(?:(?:25[0-5]|(?:[1-9]|1[0-9]|2[0-4])?[0-9])))))))|(?:(?:(?:(?:(?:(?:[0-9a-f]{1,4})):){0,1}(?:(?:[0-9a-f]{1,4})))?::(?:(?:(?:[0-9a-f]{1,4})):){3})(?:(?:(?:(?:(?:[0-9a-f]{1,4})):(?:(?:[0-9a-f]{1,4})))|(?:(?:(?:(?:(?:25[0-5]|(?:[1-9]|1[0-9]|2[0-4])?[0-9]))\.){3}(?:(?:25[0-5]|(?:[1-9]|1[0-9]|2[0-4])?[0-9])))))))|(?:(?:(?:(?:(?:(?:[0-9a-f]{1,4})):){0,2}(?:(?:[0-9a-f]{1,4})))?::(?:(?:(?:[0-9a-f]{1,4})):){2})(?:(?:(?:(?:(?:[0-9a-f]{1,4})):(?:(?:[0-9a-f]{1,4})))|(?:(?:(?:(?:(?:25[0-5]|(?:[1-9]|1[0-9]|2[0-4])?[0-9]))\.){3}(?:(?:25[0-5]|(?:[1-9]|1[0-9]|2[0-4])?[0-9])))))))|(?:(?:(?:(?:(?:(?:[0-9a-f]{1,4})):){0,3}(?:(?:[0-9a-f]{1,4})))?::(?:(?:[0-9a-f]{1,4})):)(?:(?:(?:(?:(?:[0-9a-f]{1,4})):(?:(?:[0-9a-f]{1,4})))|(?:(?:(?:(?:(?:25[0-5]|(?:[1-9]|1[0-9]|2[0-4])?[0-9]))\.){3}(?:(?:25[0-5]|(?:[1-9]|1[0-9]|2[0-4])?[0-9])))))))|(?:(?:(?:(?:(?:(?:[0-9a-f]{1,4})):){0,4}(?:(?:[0-9a-f]{1,4})))?::)(?:(?:(?:(?:(?:[0-9a-f]{1,4})):(?:(?:[0-9a-f]{1,4})))|(?:(?:(?:(?:(?:25[0-5]|(?:[1-9]|1[0-9]|2[0-4])?[0-9]))\.){3}(?:(?:25[0-5]|(?:[1-9]|1[0-9]|2[0-4])?[0-9])))))))|(?:(?:(?:(?:(?:(?:[0-9a-f]{1,4})):){0,5}(?:(?:[0-9a-f]{1,4})))?::)(?:(?:[0-9a-f]{1,4})))|(?:(?:(?:(?:(?:(?:[0-9a-f]{1,4})):){0,6}(?:(?:[0-9a-f]{1,4})))?::))))\])(:[0-9]+)?(?:/(?:[\pL\pN\-._\~!$&'()*+,;=:@]|%[0-9A-Fa-f]{2})*)*(?:\?(?:[\pL\pN\-._\~!$&'\[\]()*+,;=:@/?]|%[0-9A-Fa-f]{2})*)?(?:\#(?:[\pL\pN\-._\~!$&'()*+,;=:@/?]|%[0-9A-Fa-f]{2})*)?$"#)).expect("Laravel's URL pattern")
    });

    &PATTERN
}

#[cfg(test)]
mod url_tests {
    use super::is_url;

    #[test]
    fn urls_are_read_as_laravel_reads_them() {
        for url in [
            "https://cdn.example.com/logo.png",
            "http://bank.example.com:8080/a?x=1#top",
            "ftp://x/y.png",
            "HTTPS://EXAMPLE.COM",
            "https://bücher.de/ñ",
            "http://127.0.0.1/a",
            "http://[::1]/",
        ] {
            assert!(is_url(url), "{url}");
        }
        for url in [
            "not a url",
            "",
            "https://",
            "//example.com/a.png",
            "javascript:alert(1)",
            "https://exa mple.com",
        ] {
            assert!(!is_url(url), "{url}");
        }
    }
}
