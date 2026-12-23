//! PHP's `serialize()` and `unserialize()` of the shapes both backends write where the other reads: a
//! string, `s:<length in bytes>:"<value>";`, and an array of strings by string key,
//! `a:<count>:{<key><value>…}`.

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

/// The serialized string `serialized` starts with, and what follows it.
fn leading_string(serialized: &str) -> Option<(&str, &str)> {
    let (length, rest) = serialized.strip_prefix("s:")?.split_once(":\"")?;
    let length: usize = length.parse().ok()?;

    Some((rest.get(..length)?, rest.get(length..)?.strip_prefix("\";")?))
}

#[cfg(test)]
mod tests {
    use super::{serialize_string, serialize_string_map, unserialize_string, unserialize_string_map};

    #[test]
    fn strings_by_key_read_back_as_php_writes_them() {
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
