//! The rule engine of `AutomationRuleService`: `normalizeRuleJson` and `JWadhams\JsonLogic::apply`
//! (`jwadhams/json-logic-php` 1.5) over the operators `RuleConditions` accepts, with PHP's values
//! and loose comparisons, so a rule matches exactly the transactions it matches in PHP.
//!
//! Conditions saved through the settings form aren't checked against `RuleConditions`, so a rule
//! may hold any JsonLogic. Partial: an operator outside `and`, `or`, `!`, `==`, `!=`, `>`, `>=`,
//! `<`, `<=`, `in` and `var` never matches here, where PHP evaluates the rest of the library's
//! (`if`, `cat`, `+`, `missing`…).

use std::cmp::Ordering;

use serde_json::Value;

/// A PHP value as `json_decode($json, true)` gives it.
#[derive(Clone, Debug, PartialEq)]
pub enum LooseValue {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    /// An ordered array: a JSON list keys its items 0, 1…, an object its members by name.
    Array(Vec<(Key, LooseValue)>),
}

/// An array key: PHP stores a decimal integer string key as that integer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Key {
    Int(i64),
    Str(String),
}

/// Why PHP threw (an unknown operator, a missing argument, a `TypeError`, a warning Laravel turns
/// into an `ErrorException`): the rule then doesn't match.
#[derive(Debug)]
pub struct Thrown;

type Eval = Result<LooseValue, Thrown>;

impl Key {
    fn of(name: &str) -> Self {
        let canonical = name == "0"
            || (!name.starts_with('0') && !name.starts_with("-0") && name != "-" && {
                let digits = name.strip_prefix('-').unwrap_or(name);
                !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
            });

        match name.parse() {
            Ok(int) if canonical => Self::Int(int),
            _ => Self::Str(name.to_owned()),
        }
    }
}

impl From<&Value> for LooseValue {
    fn from(value: &Value) -> Self {
        match value {
            Value::Null => Self::Null,
            Value::Bool(bool) => Self::Bool(*bool),
            Value::Number(number) => number
                .as_i64()
                .map_or_else(|| Self::Float(number.as_f64().unwrap_or_default()), Self::Int),
            Value::String(text) => Self::Str(text.clone()),
            Value::Array(items) => Self::Array(
                (0_i64..)
                    .zip(items)
                    .map(|(index, item)| (Key::Int(index), item.into()))
                    .collect(),
            ),
            Value::Object(members) => {
                let mut entries: Vec<(Key, Self)> = Vec::with_capacity(members.len());
                for (name, member) in members {
                    let key = Key::of(name);
                    match entries.iter_mut().find(|(existing, _)| *existing == key) {
                        Some(entry) => entry.1 = member.into(),
                        None => entries.push((key, member.into())),
                    }
                }
                Self::Array(entries)
            }
        }
    }
}

impl LooseValue {
    /// A string-keyed array, such as the data a rule reads.
    pub fn record<'a>(fields: impl IntoIterator<Item = (&'a str, Self)>) -> Self {
        Self::Array(
            fields
                .into_iter()
                .map(|(name, value)| (Key::Str(name.to_owned()), value))
                .collect(),
        )
    }

    fn get(&self, key: &Key) -> Option<&Self> {
        let Self::Array(entries) = self else {
            return None;
        };

        entries
            .iter()
            .find(|(existing, _)| existing == key)
            .map(|(_, value)| value)
    }

    fn is_list(entries: &[(Key, Self)]) -> bool {
        (0_i64..).zip(entries).all(|(index, (key, _))| *key == Key::Int(index))
    }

    /// `(bool) $value`.
    fn is_true(&self) -> bool {
        match self {
            Self::Null => false,
            Self::Bool(bool) => *bool,
            Self::Int(int) => *int != 0,
            Self::Float(float) => *float != 0.0,
            Self::Str(text) => !text.is_empty() && text != "0",
            Self::Array(entries) => !entries.is_empty(),
        }
    }

    /// `JsonLogic::truthy`: PHP's truthiness, but `"0"` is true, as in JavaScript.
    fn truthy(&self) -> bool {
        matches!(self, Self::Str(text) if text == "0") || self.is_true()
    }

    /// The string a scalar coerces to where PHP expects one (`strpos`, `explode`).
    fn to_text(&self) -> Result<String, Thrown> {
        Ok(match self {
            Self::Null | Self::Bool(false) => String::new(),
            Self::Bool(true) => "1".to_owned(),
            Self::Int(int) => int.to_string(),
            Self::Float(float) => float_to_string(*float),
            Self::Str(text) => text.clone(),
            Self::Array(_) => return Err(Thrown),
        })
    }
}

/// `mb_strtolower`, which since PHP 8.3 applies the final sigma rule too.
pub fn lowercase(text: &str) -> String {
    text.to_lowercase()
}

/// `normalizeRuleJson`: decodes a rule stored as a JSON string and lowercases its text, but the
/// variable a text condition reads, so a rule matches whatever case it was typed in.
pub fn normalize(rule: LooseValue) -> LooseValue {
    const TEXT_FIELDS: [&str; 4] = ["description", "notes", "creditor_name", "debtor_name"];

    match rule {
        LooseValue::Str(text) => match serde_json::from_str::<Value>(&text) {
            Ok(decoded @ (Value::Array(_) | Value::Object(_))) => normalize((&decoded).into()),
            _ => LooseValue::Str(lowercase(&text)),
        },
        LooseValue::Array(entries) if LooseValue::is_list(&entries) => LooseValue::Array(
            entries
                .into_iter()
                .map(|(key, item)| {
                    let item = match item {
                        LooseValue::Str(text) if key == Key::Int(0) => LooseValue::Str(lowercase(&text)),
                        LooseValue::Array(_)
                            if matches!(
                                item.get(&Key::Str("var".to_owned())),
                                Some(LooseValue::Str(name)) if TEXT_FIELDS.contains(&name.as_str())
                            ) =>
                        {
                            item
                        }
                        item => normalize(item),
                    };
                    (key, item)
                })
                .collect(),
        ),
        LooseValue::Array(entries) => LooseValue::Array(
            entries
                .into_iter()
                .map(|(key, value)| (key, normalize(value)))
                .collect(),
        ),
        scalar => scalar,
    }
}

/// Whether a normalized rule holds for `data`: `JsonLogic::apply($rule, $data) === true`, with
/// anything PHP would throw reading as no match.
pub fn holds(rule: &LooseValue, data: &LooseValue) -> bool {
    matches!(apply(rule, data), Ok(LooseValue::Bool(true)))
}

fn is_logic(value: &LooseValue) -> bool {
    matches!(value, LooseValue::Array(entries) if entries.len() == 1 && matches!(entries[0].0, Key::Str(_)))
}

fn apply(logic: &LooseValue, data: &LooseValue) -> Eval {
    if !is_logic(logic) {
        return match logic {
            LooseValue::Array(entries) => Ok(LooseValue::Array(
                entries
                    .iter()
                    .map(|(key, value)| Ok((key.clone(), apply(value, data)?)))
                    .collect::<Result<_, Thrown>>()?,
            )),
            scalar => Ok(scalar.clone()),
        };
    }

    let LooseValue::Array(entries) = logic else {
        return Err(Thrown);
    };
    let (Key::Str(operator), values) = &entries[0] else {
        return Err(Thrown);
    };
    // `get_values`: a lone argument stands for a list of it.
    let values: Vec<(Key, LooseValue)> = match values {
        LooseValue::Array(arguments) if !is_logic(values) => arguments.clone(),
        value => vec![(Key::Int(0), value.clone())],
    };

    match operator.as_str() {
        "and" | "or" => {
            let stop_when = operator == "or";
            let mut current = None;
            for (_, value) in &values {
                let result = apply(value, data)?;
                if result.truthy() == stop_when {
                    return Ok(result);
                }
                current = Some(result);
            }
            // An empty list leaves `$current` undefined: a warning, which Laravel throws.
            current.ok_or(Thrown)
        }
        "==" | "!=" | ">" | ">=" | "<" | "<=" | "!" | "in" | "var" => {
            let arguments = values
                .iter()
                .map(|(key, value)| Ok((key.clone(), apply(value, data)?)))
                .collect::<Result<Vec<_>, Thrown>>()?;
            operate(operator, arguments, data)
        }
        _ => Err(Thrown),
    }
}

fn operate(operator: &str, arguments: Vec<(Key, LooseValue)>, data: &LooseValue) -> Eval {
    let comparison = |arguments| -> Result<(LooseValue, LooseValue), Thrown> {
        let [a, b] = bind(arguments, &["a", "b"], 2)?;
        Ok((a.unwrap_or(LooseValue::Null), b.unwrap_or(LooseValue::Null)))
    };

    Ok(match operator {
        "==" => comparison(arguments).map(|(a, b)| LooseValue::Bool(compare(&a, &b) == 0))?,
        "!=" => comparison(arguments).map(|(a, b)| LooseValue::Bool(compare(&a, &b) != 0))?,
        ">" => comparison(arguments).map(|(a, b)| LooseValue::Bool(compare(&b, &a) < 0))?,
        ">=" => comparison(arguments).map(|(a, b)| LooseValue::Bool(compare(&b, &a) <= 0))?,
        "<" | "<=" => {
            let [a, b, c] = bind(arguments, &["a", "b", "c"], 2)?;
            let (a, b) = (a.unwrap_or(LooseValue::Null), b.unwrap_or(LooseValue::Null));
            let below = |x: &LooseValue, y: &LooseValue| match operator {
                "<" => compare(x, y) < 0,
                _ => compare(x, y) <= 0,
            };
            LooseValue::Bool(match c {
                None | Some(LooseValue::Null) => below(&a, &b),
                Some(c) => below(&a, &b) && below(&b, &c),
            })
        }
        "!" => {
            let [a] = bind(arguments, &["a"], 1)?;
            LooseValue::Bool(!a.unwrap_or(LooseValue::Null).truthy())
        }
        "in" => {
            let (needle, haystack) = comparison(arguments)?;
            LooseValue::Bool(match haystack {
                LooseValue::Array(items) => items.iter().any(|(_, item)| compare(&needle, item) == 0),
                LooseValue::Str(text) => text.contains(&needle.to_text()?),
                _ => false,
            })
        }
        _ => {
            let [name, default] = bind(arguments, &["a", "default"], 0)?;
            variable(
                name.unwrap_or(LooseValue::Null),
                default.unwrap_or(LooseValue::Null),
                data,
            )?
        }
    })
}

/// `call_user_func_array` on a closure taking `parameters`: integer keys pass positionally (extra
/// ones are dropped), string keys by name, and a missing required parameter throws.
fn bind<const N: usize>(
    arguments: Vec<(Key, LooseValue)>,
    parameters: &[&str; N],
    required: usize,
) -> Result<[Option<LooseValue>; N], Thrown> {
    let mut slots: [Option<LooseValue>; N] = std::array::from_fn(|_| None);
    let (mut position, mut named) = (0, false);
    for (key, value) in arguments {
        match key {
            Key::Int(_) if named => return Err(Thrown),
            Key::Int(_) => {
                if let Some(slot) = slots.get_mut(position) {
                    *slot = Some(value);
                }
                position += 1;
            }
            Key::Str(name) => {
                named = true;
                let index = parameters
                    .iter()
                    .position(|parameter| *parameter == name)
                    .ok_or(Thrown)?;
                if slots[index].is_some() {
                    return Err(Thrown);
                }
                slots[index] = Some(value);
            }
        }
    }

    if slots[..required].iter().any(Option::is_none) {
        return Err(Thrown);
    }

    Ok(slots)
}

/// The `var` operator: the whole data for no name, else each dot-separated step of the name, or the
/// default once a step is missing or null.
fn variable(name: LooseValue, default: LooseValue, data: &LooseValue) -> Eval {
    if matches!(&name, LooseValue::Null) || matches!(&name, LooseValue::Str(text) if text.is_empty()) {
        return Ok(data.clone());
    }

    let mut current = data;
    for step in name.to_text()?.split('.') {
        match current.get(&Key::of(step)) {
            Some(value) if *value != LooseValue::Null => current = value,
            _ => return Ok(default),
        }
    }

    Ok(current.clone())
}

/// `zend_compare`: below zero, zero or above zero as `$a` is smaller than, loosely equal to or
/// greater than `$b`.
fn compare(a: &LooseValue, b: &LooseValue) -> i32 {
    use LooseValue::{Array, Bool, Float, Int, Null, Str};

    match (a, b) {
        (Int(x), Int(y)) => ordering(x.cmp(y)),
        (Int(_) | Float(_), Int(_) | Float(_)) => compare_floats(as_float(a), as_float(b)),
        (Array(x), Array(y)) => compare_arrays(x, y),
        (Null, Null) => 0,
        (Str(x), Str(y)) => compare_strings(x, y),
        (Null, Str(text)) => -i32::from(!text.is_empty()),
        (Str(text), Null) => i32::from(!text.is_empty()),
        (Int(_) | Float(_), Str(text)) => compare_number_to_string(a, text),
        (Str(text), Int(_) | Float(_)) => -compare_number_to_string(b, text),
        (Null | Bool(false), _) => -i32::from(b.is_true()),
        (Bool(true), _) => i32::from(!b.is_true()),
        (_, Null | Bool(false)) => i32::from(a.is_true()),
        (_, Bool(true)) => -i32::from(!a.is_true()),
        (Array(_), _) => 1,
        (_, Array(_)) => -1,
    }
}

#[allow(
    clippy::cast_precision_loss,
    reason = "PHP compares an integer with a float as a double"
)]
fn as_float(number: &LooseValue) -> f64 {
    match number {
        LooseValue::Int(int) => *int as f64,
        LooseValue::Float(float) => *float,
        _ => 0.0,
    }
}

fn ordering(ordering: Ordering) -> i32 {
    match ordering {
        Ordering::Less => -1,
        Ordering::Equal => 0,
        Ordering::Greater => 1,
    }
}

/// `ZEND_THREEWAY_COMPARE` on doubles: a NaN compares greater.
fn compare_floats(x: f64, y: f64) -> i32 {
    if x == y {
        0
    } else if x < y {
        -1
    } else {
        1
    }
}

fn compare_arrays(x: &[(Key, LooseValue)], y: &[(Key, LooseValue)]) -> i32 {
    if x.len() != y.len() {
        return ordering(x.len().cmp(&y.len()));
    }

    for (key, value) in x {
        let Some((_, other)) = y.iter().find(|(other, _)| other == key) else {
            return 1;
        };
        let compared = compare(value, other);
        if compared != 0 {
            return compared;
        }
    }

    0
}

/// A numeric string, as `is_numeric_string` reads one: surrounding whitespace allowed, and whether
/// an integer overflowed into a float (its sign).
enum Numeric {
    Int(i64),
    Float(f64, i32),
}

fn numeric(text: &str) -> Option<Numeric> {
    let whitespace = [' ', '\t', '\n', '\r', '\x0B', '\x0C'];
    let trimmed = text.trim_start_matches(whitespace).trim_end_matches(whitespace);
    let unsigned = trimmed.strip_prefix(['+', '-']).unwrap_or(trimmed);
    let (mantissa, exponent) = match unsigned.find(['e', 'E']) {
        Some(at) => (&unsigned[..at], Some(&unsigned[at + 1..])),
        None => (unsigned, None),
    };
    let (integral, fraction) = match mantissa.split_once('.') {
        Some((integral, fraction)) => (integral, Some(fraction)),
        None => (mantissa, None),
    };
    let digits = |part: &str| part.bytes().all(|byte| byte.is_ascii_digit());
    let valid_mantissa = digits(integral)
        && fraction.is_none_or(digits)
        && (!integral.is_empty() || fraction.is_some_and(|fraction| !fraction.is_empty()));
    let valid_exponent = exponent.is_none_or(|exponent| {
        let exponent = exponent.strip_prefix(['+', '-']).unwrap_or(exponent);
        !exponent.is_empty() && digits(exponent)
    });
    if !valid_mantissa || !valid_exponent {
        return None;
    }

    if fraction.is_none() && exponent.is_none() {
        if let Ok(int) = trimmed.parse::<i64>() {
            return Some(Numeric::Int(int));
        }
        let sign = if trimmed.starts_with('-') { -1 } else { 1 };
        return trimmed.parse().ok().map(|float| Numeric::Float(float, sign));
    }

    trimmed.parse().ok().map(|float| Numeric::Float(float, 0))
}

/// `zendi_smart_strcmp`: numerically when both are numeric strings, else byte by byte.
#[allow(
    clippy::cast_precision_loss,
    reason = "PHP compares an integer with a float as a double"
)]
fn compare_strings(x: &str, y: &str) -> i32 {
    let (Some(first), Some(second)) = (numeric(x), numeric(y)) else {
        return ordering(x.as_bytes().cmp(y.as_bytes()));
    };

    match (first, second) {
        (Numeric::Int(a), Numeric::Int(b)) => ordering(a.cmp(&b)),
        (Numeric::Float(a, overflow_a), Numeric::Float(b, overflow_b))
            if (overflow_a != 0 && overflow_a == overflow_b && a - b == 0.0) || (a == b && !a.is_finite()) =>
        {
            ordering(x.as_bytes().cmp(y.as_bytes()))
        }
        (Numeric::Int(_), Numeric::Float(_, overflow)) if overflow != 0 => -overflow,
        (Numeric::Float(_, overflow), Numeric::Int(_)) if overflow != 0 => overflow,
        (Numeric::Int(a), Numeric::Float(b, _)) => compare_floats(a as f64, b),
        (Numeric::Float(a, _), Numeric::Int(b)) => compare_floats(a, b as f64),
        (Numeric::Float(a, _), Numeric::Float(b, _)) => compare_floats(a, b),
    }
}

/// `compare_longs_to_string` and `compare_doubles_to_string`: numerically when the string is
/// numeric, else the number as a string, byte by byte.
#[allow(
    clippy::cast_precision_loss,
    reason = "PHP compares an integer with a float as a double"
)]
fn compare_number_to_string(number: &LooseValue, text: &str) -> i32 {
    match (number, numeric(text)) {
        (LooseValue::Int(a), Some(Numeric::Int(b))) => ordering(a.cmp(&b)),
        (_, Some(Numeric::Int(b))) => compare_floats(as_float(number), b as f64),
        (_, Some(Numeric::Float(b, _))) => compare_floats(as_float(number), b),
        (_, None) => {
            let written = number.to_text().unwrap_or_default();
            ordering(written.as_bytes().cmp(text.as_bytes()))
        }
    }
}

/// A float as PHP writes it in a string: `precision` (14) significant digits, in exponent form
/// below 1e-4 or from 1e15 (`zend_gcvt`).
pub fn float_to_string(float: f64) -> String {
    const PRECISION: i32 = 14;

    if float.is_nan() {
        return "NAN".to_owned();
    }
    if float.is_infinite() {
        return if float > 0.0 { "INF" } else { "-INF" }.to_owned();
    }

    let sign = if float.is_sign_negative() { "-" } else { "" };
    if float == 0.0 {
        return format!("{sign}0");
    }

    let scientific = format!("{:.*e}", (PRECISION - 1) as usize, float.abs());
    let (mantissa, exponent) = scientific.split_once('e').unwrap_or((&scientific, "0"));
    let digits: String = mantissa.chars().filter(char::is_ascii_digit).collect();
    let digits = digits.trim_end_matches('0');
    let digits = if digits.is_empty() { "0" } else { digits };
    let point = exponent.parse::<i32>().unwrap_or_default() + 1;

    let written = if if point < 0 { point < -3 } else { point > PRECISION } {
        let exponent = point - 1;
        let (first, rest) = digits.split_at(1);
        let rest = if rest.is_empty() { "0" } else { rest };
        let exponent_sign = if exponent < 0 { '-' } else { '+' };
        format!("{first}.{rest}E{exponent_sign}{}", exponent.abs())
    } else if point <= 0 {
        format!("0.{}{digits}", "0".repeat(point.unsigned_abs() as usize))
    } else {
        let point = point as usize;
        if digits.len() <= point {
            format!("{digits}{}", "0".repeat(point - digits.len()))
        } else {
            format!("{}.{}", &digits[..point], &digits[point..])
        }
    };

    format!("{sign}{written}")
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn data() -> LooseValue {
        LooseValue::record([
            ("description", LooseValue::Str("grocery store".to_owned())),
            ("amount", LooseValue::Float(-50.0)),
            ("notes", LooseValue::Null),
        ])
    }

    fn holds_json(rule: Value) -> bool {
        holds(&normalize((&rule).into()), &data())
    }

    #[test]
    fn floats_are_written_with_fourteen_significant_digits() {
        assert_eq!(float_to_string(-50.0), "-50");
        assert_eq!(float_to_string(1e20), "1.0E+20");
        assert_eq!(float_to_string(1e14), "1.0E+14");
        assert_eq!(float_to_string(1e13), "10000000000000");
        assert_eq!(float_to_string(0.00001), "1.0E-5");
        assert_eq!(float_to_string(0.0001), "0.0001");
        assert_eq!(float_to_string(1.0 / 3.0), "0.33333333333333");
        assert_eq!(float_to_string(123_456_789_012_345.0), "1.2345678901234E+14");
        assert_eq!(float_to_string(-0.0), "-0");
        assert_eq!(float_to_string(0.1 + 0.2), "0.3");
    }

    #[test]
    fn text_conditions_ignore_case() {
        assert!(holds_json(json!({ "in": ["GROCERY", { "var": "description" }] })));
        assert!(holds_json(json!({ "!": { "in": ["x", { "var": "notes" }] } })));
        assert!(holds_json(json!({ "<": [{ "var": "amount" }, "abc"] })));
        assert!(!holds_json(json!({ "and": [] })));
        assert!(!holds_json(json!({ "!": { "and": [] } })));
        assert!(holds_json(json!({ "==": { "a": 1, "b": 1 } })));
        assert_eq!(lowercase("ΟΔΟΣ"), "οδος");
    }
}
