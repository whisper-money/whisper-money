//! PHP's `json_encode()` as a request body leaves the PHP app: with its default flags, slashes are
//! escaped (`\/`) and every character outside ASCII is written as `\uXXXX` (a surrogate pair past
//! the Basic Multilingual Plane). An outbound body Rust must send byte for byte, such as a prompt,
//! goes through [`encode`], [`encode_unescaped`] for `JSON_UNESCAPED_UNICODE | JSON_UNESCAPED_SLASHES`,
//! or [`encode_with`] for any other mix of those flags and `JSON_PRETTY_PRINT`.
//! A float is written as PHP writes it, at `serialize_precision = -1`: without a zero fraction
//! (`43`, not `43.0`) and in PHP's exponent form past its range (`1.0e-5`, `1.0e+17`).

use std::fmt::Write as _;

use serde_json::Value;

/// The `json_encode()` flags this module writes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Flags {
    /// `JSON_UNESCAPED_SLASHES`.
    pub unescaped_slashes: bool,
    /// `JSON_UNESCAPED_UNICODE`.
    pub unescaped_unicode: bool,
    /// `JSON_PRETTY_PRINT`: four spaces a level, `": "` between a key and its value.
    pub pretty_print: bool,
}

/// `json_encode($value)`.
#[must_use]
pub fn encode(value: &Value) -> String {
    encode_with(value, Flags::default())
}

/// `json_encode($value, JSON_UNESCAPED_UNICODE | JSON_UNESCAPED_SLASHES)`: still escaping U+2028
/// and U+2029, which only `JSON_UNESCAPED_LINE_TERMINATORS` leaves alone.
#[must_use]
pub fn encode_unescaped(value: &Value) -> String {
    encode_with(
        value,
        Flags {
            unescaped_slashes: true,
            unescaped_unicode: true,
            pretty_print: false,
        },
    )
}

/// `json_encode($value, $flags)`.
#[must_use]
pub fn encode_with(value: &Value, flags: Flags) -> String {
    let mut out = String::new();
    write_value(&mut out, value, flags, 0);
    out
}

fn write_value(out: &mut String, value: &Value, flags: Flags, depth: usize) {
    match value {
        Value::Number(number) => match number.as_f64().filter(|_| number.is_f64()) {
            Some(float) => write_float(out, float),
            None => out.push_str(&number.to_string()),
        },
        Value::Null | Value::Bool(_) => out.push_str(&value.to_string()),
        Value::String(text) => write_string(out, text, flags),
        Value::Array(items) => write_container(out, ('[', ']'), items.iter().map(|item| (None, item)), flags, depth),
        Value::Object(map) => write_container(
            out,
            ('{', '}'),
            map.iter().map(|(key, item)| (Some(key.as_str()), item)),
            flags,
            depth,
        ),
    }
}

/// A list or an object: an empty one stays on its line (`[]`, `{}`), even pretty printed.
fn write_container<'a>(
    out: &mut String,
    (open, close): (char, char),
    entries: impl ExactSizeIterator<Item = (Option<&'a str>, &'a Value)>,
    flags: Flags,
    depth: usize,
) {
    out.push(open);
    let empty = entries.len() == 0;
    for (index, (key, item)) in entries.enumerate() {
        if index > 0 {
            out.push(',');
        }
        if flags.pretty_print {
            out.push('\n');
            out.push_str(&"    ".repeat(depth + 1));
        }
        if let Some(key) = key {
            write_string(out, key, flags);
            out.push_str(if flags.pretty_print { ": " } else { ":" });
        }
        write_value(out, item, flags, depth + 1);
    }
    if flags.pretty_print && !empty {
        out.push('\n');
        out.push_str(&"    ".repeat(depth));
    }
    out.push(close);
}

/// PHP's `smart_str_append_double()` at precision 17 in mode 0: the shortest digits that read back
/// as the same float, in exponent form when the decimal point falls more than four places before
/// them or past the seventeenth digit.
fn write_float(out: &mut String, float: f64) {
    if float == 0.0 {
        out.push_str(if float.is_sign_negative() { "-0" } else { "0" });
        return;
    }
    let scientific = format!("{float:e}");
    let (mantissa, exponent) = scientific.split_once('e').unwrap_or((&scientific, "0"));
    let exponent: i32 = exponent.parse().unwrap_or_default();
    let (sign, mantissa) = mantissa.strip_prefix('-').map_or(("", mantissa), |rest| ("-", rest));
    let digits: String = mantissa.chars().filter(char::is_ascii_digit).collect();
    let (first, rest) = digits.split_at(1);
    let point = exponent + 1;
    out.push_str(sign);

    if !(-3..=17).contains(&point) {
        let rest = if rest.is_empty() { "0" } else { rest };
        let exponent_sign = if exponent < 0 { '-' } else { '+' };
        let _ = write!(out, "{first}.{rest}e{exponent_sign}{}", exponent.abs());
    } else if point <= 0 {
        let zeros = usize::try_from(-point).unwrap_or_default();
        let _ = write!(out, "0.{}{digits}", "0".repeat(zeros));
    } else {
        let point = usize::try_from(point).unwrap_or_default();
        if digits.len() <= point {
            let _ = write!(out, "{digits}{}", "0".repeat(point - digits.len()));
        } else {
            let _ = write!(out, "{}.{}", &digits[..point], &digits[point..]);
        }
    }
}

fn write_string(out: &mut String, text: &str, flags: Flags) {
    out.push('"');
    for character in text.chars() {
        match character {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '/' if !flags.unescaped_slashes => out.push_str("\\/"),
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            control if u32::from(control) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", u32::from(control));
            }
            wide if !flags.unescaped_unicode && !wide.is_ascii() => {
                let mut units = [0u16; 2];
                for unit in wide.encode_utf16(&mut units) {
                    let _ = write!(out, "\\u{unit:04x}");
                }
            }
            plain => out.push(plain),
        }
    }
    out.push('"');
}

/// PHP's `json_last_error_msg()` for the failures a hand-edited file or a broken answer runs into.
pub fn last_error_msg(bytes: &[u8], error: &serde_json::Error) -> &'static str {
    if std::str::from_utf8(bytes).is_err() {
        "Malformed UTF-8 characters, possibly incorrectly encoded"
    } else if error.to_string().starts_with("control character") {
        "Control character error, possibly incorrectly encoded"
    } else {
        "Syntax error"
    }
}

/// `value` as it reads once PHP's `json_encode` has saved it: `12.0` is stored as `12`.
#[must_use]
pub fn stored(value: &Value) -> Value {
    serde_json::from_str(&encode(value)).unwrap_or_else(|_| value.clone())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn escapes_slashes_and_non_ascii_as_php_does() {
        let value = json!({ "a": "é/ü — 😀", "b": [1, 2.5, true, null], "c": "line\nbreak \"quoted\"" });

        assert_eq!(
            encode(&value),
            r#"{"a":"\u00e9\/\u00fc \u2014 \ud83d\ude00","b":[1,2.5,true,null],"c":"line\nbreak \"quoted\""}"#
        );
    }

    #[test]
    fn leaves_slashes_and_unicode_alone_when_asked_but_not_line_terminators() {
        let value = json!({ "a": "é/ü \u{2028}\u{2029} 😀" });

        assert_eq!(encode_unescaped(&value), "{\"a\":\"é/ü \\u2028\\u2029 😀\"}");
    }

    #[test]
    fn pretty_prints_as_php_does() {
        let value = json!({ "a": [1, { "b": "é/" }], "c": {}, "d": [] });
        let flags = Flags {
            unescaped_unicode: true,
            pretty_print: true,
            ..Flags::default()
        };

        assert_eq!(
            encode_with(&value, flags),
            "{\n    \"a\": [\n        1,\n        {\n            \"b\": \"é\\/\"\n        }\n    ],\n    \"c\": {},\n    \"d\": []\n}"
        );
    }

    #[test]
    fn writes_floats_as_php_does() {
        let cases = [
            (-43.0, "-43"),
            (0.5, "0.5"),
            (-0.0, "-0"),
            (1e14, "100000000000000"),
            (1e16, "10000000000000000"),
            (1e17, "1.0e+17"),
            (1.234_567_890_123_456_8e17, "1.2345678901234568e+17"),
            (0.0001, "0.0001"),
            (0.000_15, "0.00015"),
            (1e-5, "1.0e-5"),
            (1.5e-5, "1.5e-5"),
            (1e-8, "1.0e-8"),
            (-2.5e-7, "-2.5e-7"),
            (0.1 + 0.2, "0.30000000000000004"),
            (123.456, "123.456"),
            (1.5e300, "1.5e+300"),
        ];

        for (float, php) in cases {
            assert_eq!(encode(&json!(float)), php, "{float:e}");
        }
    }
}
