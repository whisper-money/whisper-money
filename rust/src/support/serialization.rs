//! PHP's `serialize()` format, which some cache rows ([`super::cache_store`]) and the encrypted
//! two-factor columns of `users` ([`super::crypt`]) are stored in: a string,
//! `s:<length in bytes>:"<value>";`, an array of strings by string key,
//! `a:<count>:{<key><value>…}`, and lists and arrays by string key of those, integers, booleans and `null`.

use serde_json::{Map, Value};

/// `serialize($value)` of a PHP string: its length counts bytes, not characters.
#[must_use]
pub fn serialize_string(value: &str) -> String {
    format!("s:{}:\"{value}\";", value.len())
}

/// The string `serialized` holds, or none when it holds anything else (`N;`, a number, an array) or
/// isn't PHP's serialization at all.
#[must_use]
pub fn unserialize_string(serialized: &str) -> Option<String> {
    let (length, rest) = serialized.strip_prefix("s:")?.split_once(':')?;
    let length: usize = length.parse().ok()?;
    rest.strip_prefix('"')
        .and_then(|rest| rest.strip_suffix("\";"))
        .filter(|value| value.len() == length)
        .map(str::to_owned)
}

/// `serialize($values)` of a PHP array of strings by string key.
#[must_use]
pub fn serialize_string_map(values: &[(String, String)]) -> String {
    let entries: String = values
        .iter()
        .flat_map(|(key, value)| [serialize_string(key), serialize_string(value)])
        .collect();

    format!("a:{}:{{{entries}}}", values.len())
}

/// The strings by key `serialized` holds, or none when it is anything but an array of just those.
#[must_use]
pub fn unserialize_string_map(serialized: &str) -> Option<Vec<(String, String)>> {
    let (count, rest) = serialized.strip_prefix("a:")?.split_once(":{")?;
    let mut rest = rest.strip_suffix('}')?;
    let mut values = Vec::new();
    while !rest.is_empty() {
        let (key, after) = leading_string(rest)?;
        let (value, after) = leading_string(after)?;
        values.push((key.to_owned(), value.to_owned()));
        rest = after;
    }

    (count.parse() == Ok(values.len())).then_some(values)
}

/// `serialize($value)` of a value made of lists, arrays by string key, strings, integers, booleans and
/// `null`, or none when it holds anything else.
#[must_use]
pub fn serialize_value(value: &Value) -> Option<String> {
    Some(match value {
        Value::Null => "N;".to_owned(),
        Value::Bool(value) => format!("b:{};", u8::from(*value)),
        Value::Number(value) => format!("i:{};", value.as_i64()?),
        Value::String(value) => serialize_string(value),
        Value::Object(values) => {
            let entries: String = values
                .iter()
                .map(|(key, value)| Some(serialize_string(key) + &serialize_value(value)?))
                .collect::<Option<_>>()?;

            format!("a:{}:{{{entries}}}", values.len())
        }
        Value::Array(values) => {
            let entries: String = values
                .iter()
                .enumerate()
                .map(|(index, value)| Some(format!("i:{index};") + &serialize_value(value)?))
                .collect::<Option<_>>()?;

            format!("a:{}:{{{entries}}}", values.len())
        }
    })
}

/// The value `serialized` holds, or none when it isn't one [`serialize_value`] writes. PHP writes an
/// empty list and an empty array by string key alike: both read as the latter.
#[must_use]
pub fn unserialize_value(serialized: &str) -> Option<Value> {
    leading_value(serialized)
        .filter(|(_, rest)| rest.is_empty())
        .map(|(value, _)| value)
}

/// The serialized value `serialized` starts with, and what follows it.
fn leading_value(serialized: &str) -> Option<(Value, &str)> {
    if let Some(rest) = serialized.strip_prefix("N;") {
        return Some((Value::Null, rest));
    }
    if serialized.starts_with("s:") {
        return leading_string(serialized).map(|(value, rest)| (value.into(), rest));
    }
    if let Some(entries) = serialized.strip_prefix("a:") {
        let (count, mut rest) = entries.split_once(":{")?;
        let count = count.parse::<usize>().ok()?;
        if rest.starts_with("i:") {
            return leading_list(rest, count);
        }
        let mut values = Map::new();
        for _ in 0..count {
            let (key, after) = leading_string(rest)?;
            let (value, after) = leading_value(after)?;
            values.insert(key.to_owned(), value);
            rest = after;
        }

        return Some((values.into(), rest.strip_prefix('}')?));
    }

    let (scalar, rest) = serialized.split_once(';')?;
    let value = match scalar.split_once(':')? {
        ("i", value) => value.parse::<i64>().ok()?.into(),
        ("b", value) => (value == "1").into(),
        _ => return None,
    };

    Some((value, rest))
}

/// The list whose `count` entries `entries` starts with, its keys counting up from zero, and what
/// follows it.
fn leading_list(entries: &str, count: usize) -> Option<(Value, &str)> {
    let mut rest = entries;
    let mut values = Vec::new();
    for index in 0..count {
        let (value, after) = leading_value(rest.strip_prefix(&format!("i:{index};"))?)?;
        values.push(value);
        rest = after;
    }

    Some((values.into(), rest.strip_prefix('}')?))
}

/// The serialized string `serialized` starts with, and what follows it.
fn leading_string(serialized: &str) -> Option<(&str, &str)> {
    let (length, rest) = serialized.strip_prefix("s:")?.split_once(":\"")?;
    let length: usize = length.parse().ok()?;

    Some((rest.get(..length)?, rest.get(length..)?.strip_prefix("\";")?))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{
        serialize_string, serialize_string_map, serialize_value, unserialize_string, unserialize_string_map,
        unserialize_value,
    };

    #[test]
    fn nested_values_read_back_as_they_are_stored() {
        for (value, serialized) in [
            (json!({ "invoice": null }), r#"a:1:{s:7:"invoice";N;}"#),
            (
                json!({ "invoice": { "amount": -3599, "currency": "é\";}", "paid": true }, "last": {} }),
                r#"a:2:{s:7:"invoice";a:3:{s:6:"amount";i:-3599;s:8:"currency";s:5:"é";}";s:4:"paid";b:1;}s:4:"last";a:0:{}}"#,
            ),
            (
                json!([{ "name": "Ñ", "logo": "/a.png" }, [1, null]]),
                r#"a:2:{i:0;a:2:{s:4:"name";s:2:"Ñ";s:4:"logo";s:6:"/a.png";}i:1;a:2:{i:0;i:1;i:1;N;}}"#,
            ),
        ] {
            assert_eq!(serialize_value(&value).as_deref(), Some(serialized));
            assert_eq!(unserialize_value(serialized), Some(value));
        }
    }

    #[test]
    fn a_value_of_another_shape_reads_as_none() {
        for other in [
            "",
            "d:1.5;",
            "a:1:{i:1;N;}",
            "a:2:{i:0;N;}",
            "a:2:{i:0;N;s:1:\"a\";N;}",
            "a:2:{s:1:\"a\";N;}",
            "N;N;",
            "{\"a\":1}",
            "O:8:\"stdClass\":0:{}",
        ] {
            assert_eq!(unserialize_value(other), None, "{other}");
        }
        assert_eq!(serialize_value(&json!([1.5])), None);
        assert_eq!(serialize_value(&json!({ "a": 1.5 })), None);
    }

    #[test]
    fn strings_by_key_read_back_as_they_are_stored() {
        let values = [("price_1", "a\";s:1:\""), ("ñ", "")].map(|(key, value)| (key.to_owned(), value.to_owned()));
        let serialized = "a:2:{s:7:\"price_1\";s:8:\"a\";s:1:\"\";s:2:\"ñ\";s:0:\"\";}";

        assert_eq!(serialize_string_map(&values), serialized);
        assert_eq!(unserialize_string_map(serialized).as_deref(), Some(&values[..]));
        assert_eq!(serialize_string_map(&[]), "a:0:{}");
        assert_eq!(unserialize_string_map("a:0:{}"), Some(Vec::new()));
    }

    #[test]
    fn anything_but_strings_by_key_reads_as_none() {
        for other in [
            "N;",
            "a:1:{i:0;s:1:\"a\";}",
            "a:2:{s:1:\"a\";s:1:\"b\";}",
            "a:1:{s:9:\"a\";s:1:\"b\";}",
            "a:1:{s:1:\"a\";N;}",
            "{\"a\":\"b\"}",
        ] {
            assert_eq!(unserialize_string_map(other), None, "{other}");
        }
    }

    #[test]
    fn a_string_serializes_with_its_length_in_bytes() {
        assert_eq!(serialize_string("Ñandú"), "s:7:\"Ñandú\";");
    }

    #[test]
    fn a_serialized_string_reads_back() {
        assert_eq!(unserialize_string("s:7:\"Ñandú\";").as_deref(), Some("Ñandú"));
        assert_eq!(unserialize_string("s:0:\"\";").as_deref(), Some(""));
    }

    #[test]
    fn anything_but_a_serialized_string_reads_as_none() {
        assert_eq!(unserialize_string("i:5;"), None);
        assert_eq!(unserialize_string("N;"), None);
        assert_eq!(unserialize_string("s:4:\"abc\";"), None);
        assert_eq!(unserialize_string("\"price_1\""), None);
    }
}
