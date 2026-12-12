//! PHP's `json_encode()` as a request body leaves the PHP app: with its default flags, slashes are
//! escaped (`\/`) and every character outside ASCII is written as `\uXXXX` (a surrogate pair past
//! the Basic Multilingual Plane). An outbound body Rust must send byte for byte, such as a prompt,
//! goes through [`encode`].

use std::fmt::Write as _;

use serde_json::Value;

/// `json_encode($value)`.
#[must_use]
pub fn encode(value: &Value) -> String {
    let mut out = String::new();
    write_value(&mut out, value);
    out
}

fn write_value(out: &mut String, value: &Value) {
    match value {
        Value::Null | Value::Bool(_) | Value::Number(_) => out.push_str(&value.to_string()),
        Value::String(text) => write_string(out, text),
        Value::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_value(out, item);
            }
            out.push(']');
        }
        Value::Object(map) => {
            out.push('{');
            for (index, (key, item)) in map.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_string(out, key);
                out.push(':');
                write_value(out, item);
            }
            out.push('}');
        }
    }
}

fn write_string(out: &mut String, text: &str) {
    out.push('"');
    for character in text.chars() {
        match character {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '/' => out.push_str("\\/"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            control if u32::from(control) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", u32::from(control));
            }
            wide if !wide.is_ascii() => {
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
}
