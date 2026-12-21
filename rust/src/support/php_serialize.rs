//! PHP's `serialize()` and `unserialize()` of a string, the one shape both backends write where the
//! other reads: `s:<length in bytes>:"<value>";`.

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

#[cfg(test)]
mod tests {
    use super::{serialize_string, unserialize_string};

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
