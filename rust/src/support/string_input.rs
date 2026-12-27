//! Symfony's `StringInput`: a console command line split into arguments as PHP's console splits
//! it, never by a shell.

use std::sync::LazyLock;

use regex::bytes::Regex;

/// PHP's `\s` without the `u` flag: ASCII whitespace only.
const SPACE_CHARS: &str = r"\t\n\x0B\x0C\r ";

/// A double- or single-quoted string, with backslash escapes inside: `REGEX_QUOTED_STRING`.
const QUOTED: &str = r#"(?:"([^"\\]*(?:\\.[^"\\]*)*)"|'([^'\\]*(?:\\.[^'\\]*)*)')"#;

/// `StringInput::tokenize()`, step for step, over bytes as PHP works: whitespace separates the
/// arguments, a backslash outside quotes takes the next byte as it is (so `App\Features\Flag`
/// arrives as `AppFeaturesFlag`, in PHP too), quotes keep spaces in, C escapes inside them are
/// decoded and an `--option="a b"` is one argument.
pub fn tokenize(line: &str) -> Vec<Vec<u8>> {
    static SPACES: LazyLock<Regex> = LazyLock::new(|| anchored(&format!("[{SPACE_CHARS}]+")));
    static GLUED: LazyLock<Regex> =
        LazyLock::new(|| anchored(&format!(r#"([^="'{SPACE_CHARS}]+?)(=?)((?:{QUOTED})+)"#)));
    static QUOTED_ONLY: LazyLock<Regex> = LazyLock::new(|| anchored(QUOTED));
    static ANY_QUOTED: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(&format!("(?-u){QUOTED}")).expect("a valid pattern"));

    let mut tokens = Vec::new();
    let mut token: Option<Vec<u8>> = None;
    let mut rest = line.as_bytes();
    while let Some((&first, after)) = rest.split_first() {
        if first == b'\\' {
            let text = token.get_or_insert_default();
            if let Some((&escaped, after)) = after.split_first() {
                text.push(escaped);
                rest = after;
            } else {
                rest = after;
            }
            continue;
        }

        let consumed = if let Some(found) = SPACES.find(rest) {
            tokens.extend(token.take());
            found.end()
        } else if let Some(parts) = GLUED.captures(rest) {
            let inner = ANY_QUOTED.replace_all(&parts[3], &b"$1$2"[..]);
            let text = token.get_or_insert_default();
            text.extend_from_slice(&parts[1]);
            text.extend_from_slice(&parts[2]);
            text.extend(stripcslashes(&inner));
            parts[0].len()
        } else if let Some(found) = QUOTED_ONLY.find(rest) {
            let quoted = found.as_bytes();
            token
                .get_or_insert_default()
                .extend(stripcslashes(&quoted[1..quoted.len() - 1]));
            found.end()
        } else {
            // Symfony's last pattern takes one byte of anything but whitespace or a backslash,
            // both handled above.
            token.get_or_insert_default().push(first);
            1
        };
        rest = &rest[consumed..];
    }
    tokens.extend(token);

    tokens
}

fn anchored(pattern: &str) -> Regex {
    Regex::new(&format!("(?-u)^(?:{pattern})")).expect("a valid pattern")
}

/// PHP's `stripcslashes()`: C-style escapes (`\n`, `\x41`, `\101`…) become their bytes, a
/// backslash before anything else is dropped and a lone one at the end is kept.
fn stripcslashes(text: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text;
    while let Some((&byte, after)) = rest.split_first() {
        rest = after;
        if byte != b'\\' {
            bytes.push(byte);
            continue;
        }
        let Some((&escaped, after)) = rest.split_first() else {
            bytes.push(byte);
            break;
        };
        rest = after;
        match escaped {
            b'n' => bytes.push(b'\n'),
            b't' => bytes.push(b'\t'),
            b'r' => bytes.push(b'\r'),
            b'a' => bytes.push(0x07),
            b'v' => bytes.push(0x0B),
            b'b' => bytes.push(0x08),
            b'f' => bytes.push(0x0C),
            b'x' if rest.first().is_some_and(u8::is_ascii_hexdigit) => {
                let digits = rest
                    .iter()
                    .take(2)
                    .take_while(|digit| digit.is_ascii_hexdigit())
                    .count();
                bytes.push(number(&rest[..digits], 16));
                rest = &rest[digits..];
            }
            b'0'..=b'7' => {
                let more = rest
                    .iter()
                    .take(2)
                    .take_while(|digit| (b'0'..=b'7').contains(digit))
                    .count();
                let mut octal = vec![escaped];
                octal.extend_from_slice(&rest[..more]);
                bytes.push(number(&octal, 8));
                rest = &rest[more..];
            }
            other => bytes.push(other),
        }
    }

    bytes
}

/// The low byte of the digits read in `radix`, as PHP keeps it.
fn number(digits: &[u8], radix: u32) -> u8 {
    let value = digits
        .iter()
        .filter_map(|digit| char::from(*digit).to_digit(radix))
        .fold(0_u32, |value, digit| value * radix + digit);

    value.to_le_bytes()[0]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn split(line: &str) -> Vec<String> {
        tokenize(line)
            .iter()
            .map(|token| String::from_utf8_lossy(token).into_owned())
            .collect()
    }

    #[test]
    fn a_line_is_split_as_symfony_splits_it() {
        assert_eq!(
            split(r#"banking:notify-outage "Banco Mediolanum" --country=ES --force"#),
            ["banking:notify-outage", "Banco Mediolanum", "--country=ES", "--force"]
        );
        assert_eq!(
            split(r"feature:enable App\Features\Flag 25%"),
            ["feature:enable", "AppFeaturesFlag", "25%"]
        );
        assert_eq!(split(r#"x --name="a b" 'c d'"#), ["x", "--name=a b", "c d"]);
        assert_eq!(split("  a   b  "), ["a", "b"]);
        assert_eq!(split(r#"a\b"c d" "x\ty" "open"#), [r"a\bc d", "x\ty", "\"open"]);
        assert_eq!(split(r#""a\x41\101""#), ["aAA"]);
    }

    #[test]
    fn escapes_give_raw_bytes_as_php_does() {
        assert_eq!(tokenize(r#""\xff\777""#), [vec![0xFF, 0xFF]]);
        assert_eq!(stripcslashes(br"a\"), b"a\\");
    }
}
