//! String helpers whose output must match PHP's and Laravel's character for character: stored rows,
//! slugs and fixtures were written with it.

use std::cmp::Ordering;
use std::sync::LazyLock;

use regex::Regex;

use super::transliterations::TRANSLITERATIONS;

/// PHP's `urlencode()`, as `http_build_query()` writes a key or a value: a space is `+`, and
/// everything but letters, digits and `-_.` is percent-encoded.
#[must_use]
pub fn urlencode(value: &str) -> String {
    value
        .bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' => char::from(byte).to_string(),
            b' ' => "+".to_owned(),
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

/// PHP's `rawurlencode()`: everything but letters, digits and `-_.~` is percent-encoded.
#[must_use]
pub fn rawurlencode(value: &str) -> String {
    value
        .bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => char::from(byte).to_string(),
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

/// PHP's `rawurldecode()`: each `%XX` as its byte, a `+` kept. Bytes that don't make UTF-8 come
/// out as U+FFFD.
#[must_use]
pub fn rawurldecode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let escaped = (bytes[index] == b'%')
            .then(|| bytes.get(index + 1..index + 3))
            .flatten()
            .and_then(|hex| std::str::from_utf8(hex).ok())
            .filter(|hex| hex.bytes().all(|digit| digit.is_ascii_hexdigit()))
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        if let Some(byte) = escaped {
            decoded.push(byte);
            index += 3;
        } else {
            decoded.push(bytes[index]);
            index += 1;
        }
    }

    String::from_utf8_lossy(&decoded).into_owned()
}

/// `trim()` with its default characters, narrower than Rust's Unicode whitespace.
#[must_use]
pub fn trim(value: &str) -> &str {
    value.trim_matches(TRIMMED_CHARACTERS)
}

/// `ltrim()` with its default characters.
#[must_use]
pub fn trim_start(value: &str) -> &str {
    value.trim_start_matches(TRIMMED_CHARACTERS)
}

/// `trim(preg_replace('/\s+/', ' ', $value))`: runs of whitespace as one space, trimmed. Without `/u`
/// the pattern's `\s` is ASCII whitespace.
#[must_use]
pub fn collapse_whitespace(value: &str) -> String {
    let mut collapsed = String::with_capacity(value.len());
    let mut in_space = false;
    for character in value.chars() {
        if matches!(character, ' ' | '\t' | '\n' | '\x0B' | '\x0C' | '\r') {
            in_space = true;
            continue;
        }
        if in_space {
            collapsed.push(' ');
            in_space = false;
        }
        collapsed.push(character);
    }

    trim(&collapsed).to_owned()
}

/// `Str::slug($title)`: the title transliterated to ASCII (`Str::ascii`), lowercased, `@` spelt out,
/// anything but letters, digits, dashes and spaces dropped, and each run of dashes and spaces one
/// dash, trimmed of them at either end.
#[must_use]
pub fn slug(title: &str) -> String {
    let mut ascii = String::with_capacity(title.len());
    for character in title.chars() {
        if character.is_ascii() {
            ascii.push(character);
        } else if let Ok(found) = TRANSLITERATIONS.binary_search_by_key(&u32::from(character), |(from, _)| *from) {
            ascii.push_str(TRANSLITERATIONS[found].1);
        }
    }
    let ascii = ascii.replace('_', "-").replace('@', "-at-").to_ascii_lowercase();

    let mut slug = String::with_capacity(ascii.len());
    let mut separator = false;
    for character in ascii.chars() {
        if character == '-' || matches!(character, ' ' | '\t' | '\n' | '\x0B' | '\x0C' | '\r') {
            separator = true;
        } else if character.is_ascii_alphanumeric() {
            if separator && !slug.is_empty() {
                slug.push('-');
            }
            separator = false;
            slug.push(character);
        }
    }

    slug
}

/// `strip_tags($value)`: PHP's state machine without allowed tags. A `<` followed by whitespace is
/// text; a tag runs to the `>` that isn't inside quotes or a nested `<`; `<!--` comments run to
/// `-->`, other `<!` declarations and `<?` instructions to their `>`; NUL bytes go.
#[must_use]
pub fn strip_tags(value: &str) -> String {
    #[derive(PartialEq)]
    enum State {
        Text,
        Tag,
        Instruction,
        Declaration,
        Comment,
    }

    let bytes = value.as_bytes();
    let mut kept = Vec::with_capacity(bytes.len());
    let mut state = State::Text;
    let mut depth = 0_usize;
    let mut quote: Option<u8> = None;
    let previous = |index: usize, back: usize| index.checked_sub(back).map(|at| bytes[at]);

    for (index, &byte) in bytes.iter().enumerate() {
        match state {
            State::Text => match byte {
                0 => {}
                b'<' if bytes.get(index + 1).is_some_and(u8::is_ascii_whitespace) => kept.push(byte),
                b'<' => state = State::Tag,
                b'>' if depth > 0 => depth -= 1,
                _ => kept.push(byte),
            },
            State::Tag => match byte {
                b'<' if quote.is_none() && !bytes.get(index + 1).is_some_and(u8::is_ascii_whitespace) => depth += 1,
                b'>' if depth > 0 => depth -= 1,
                b'>' if quote.is_none() => state = State::Text,
                b'"' | b'\'' if index > 0 && quote.is_none_or(|open| open == byte) => {
                    quote = if quote.is_some() { None } else { Some(byte) };
                }
                b'!' if previous(index, 1) == Some(b'<') => state = State::Declaration,
                b'?' if previous(index, 1) == Some(b'<') => state = State::Instruction,
                _ => {}
            },
            State::Instruction => {
                if byte == b'>' && quote.is_none() && previous(index, 1) == Some(b'?') {
                    state = State::Text;
                } else if matches!(byte, b'"' | b'\'') && quote.is_none_or(|open| open == byte) {
                    quote = if quote.is_some() { None } else { Some(byte) };
                }
            }
            State::Declaration => match byte {
                b'>' if depth > 0 => depth -= 1,
                b'>' if quote.is_none() => state = State::Text,
                b'"' | b'\'' if quote.is_none_or(|open| open == byte) => {
                    quote = if quote.is_some() { None } else { Some(byte) };
                }
                b'-' if previous(index, 1) == Some(b'-') && previous(index, 2) == Some(b'!') => state = State::Comment,
                _ => {}
            },
            State::Comment => {
                if byte == b'>' && previous(index, 1) == Some(b'-') && previous(index, 2) == Some(b'-') {
                    state = State::Text;
                    quote = None;
                }
            }
        }
        if state == State::Text {
            quote = None;
        }
    }

    String::from_utf8_lossy(&kept).into_owned()
}

const TRIMMED_CHARACTERS: [char; 6] = [' ', '\t', '\n', '\r', '\0', '\x0B'];

/// `Str::limit($value, $limit, $end)`: the text cut to `limit` display columns (`mb_strwidth`, a wide
/// East Asian character counting two), trailing whitespace dropped and `end` appended, or the text
/// itself when it fits.
#[must_use]
pub fn limit(value: &str, limit: usize, end: &str) -> String {
    if mb_strwidth(value) <= limit {
        return value.to_owned();
    }

    let mut cut = String::new();
    let mut columns = 0;
    for character in value.chars() {
        columns += width(character);
        if columns > limit {
            break;
        }
        cut.push(character);
    }

    format!("{}{end}", cut.trim_end_matches(TRIMMED_CHARACTERS))
}

/// `Str::title()`, `mb_convert_case($value, MB_CASE_TITLE)`: a character after a cased letter is
/// lowercased, any other title-cased; a case-ignorable character (an apostrophe, a dot, a colon, a
/// combining mark…) keeps the word going, and an uncased one ends it.
#[must_use]
pub fn title(value: &str) -> String {
    static CASED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\p{Cased}$").expect("a valid pattern"));
    static CASE_IGNORABLE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^\p{Case_Ignorable}$").expect("a valid pattern"));

    let is = |pattern: &Regex, character: char| pattern.is_match(character.encode_utf8(&mut [0; 4]));
    let characters: Vec<char> = value.chars().collect();
    let mut titled = String::with_capacity(value.len());
    let mut in_word = false;
    for (position, &character) in characters.iter().enumerate() {
        if !in_word {
            push_titlecase(&mut titled, character);
        } else if character == 'Σ' {
            // The final sigma: no cased letter follows, case-ignorable characters aside.
            let followed_by_cased = characters[position + 1..]
                .iter()
                .find(|next| !is(&CASE_IGNORABLE, **next))
                .is_some_and(|next| is(&CASED, *next));
            titled.push(if followed_by_cased { 'σ' } else { 'ς' });
        } else {
            titled.extend(character.to_lowercase());
        }
        if !is(&CASE_IGNORABLE, character) {
            in_word = is(&CASED, character);
        }
    }
    titled
}

/// A character's full titlecase mapping, which differs from the uppercase one for the Latin
/// digraphs, the sharp s and the ligatures.
fn push_titlecase(titled: &mut String, character: char) {
    match character {
        '\u{01C4}'..='\u{01C6}' => titled.push('\u{01C5}'),
        '\u{01C7}'..='\u{01C9}' => titled.push('\u{01C8}'),
        '\u{01CA}'..='\u{01CC}' => titled.push('\u{01CB}'),
        '\u{01F1}'..='\u{01F3}' => titled.push('\u{01F2}'),
        'ß' => titled.push_str("Ss"),
        '\u{FB00}' => titled.push_str("Ff"),
        '\u{FB01}' => titled.push_str("Fi"),
        '\u{FB02}' => titled.push_str("Fl"),
        '\u{FB03}' => titled.push_str("Ffi"),
        '\u{FB04}' => titled.push_str("Ffl"),
        '\u{FB05}' | '\u{FB06}' => titled.push_str("St"),
        _ => titled.extend(character.to_uppercase()),
    }
}

/// `mb_strwidth()`: the text's display columns, a wide East Asian character counting two.
#[must_use]
pub fn mb_strwidth(value: &str) -> usize {
    value.chars().map(width).sum()
}

/// The columns `mb_strwidth` gives a character: two for the East Asian wide and fullwidth ones and
/// the emoji mbstring lists, one for any other.
fn width(character: char) -> usize {
    let code = u32::from(character);

    if WIDE.iter().any(|(from, to)| (*from..=*to).contains(&code)) {
        2
    } else {
        1
    }
}

/// The code points `mb_strwidth` counts as two columns (PHP 8.5's mbstring), as inclusive ranges.
const WIDE: [(u32, u32); 123] = [
    (0x1100, 0x115F),
    (0x231A, 0x231B),
    (0x2329, 0x232A),
    (0x23E9, 0x23EC),
    (0x23F0, 0x23F0),
    (0x23F3, 0x23F3),
    (0x25FD, 0x25FE),
    (0x2614, 0x2615),
    (0x2630, 0x2637),
    (0x2648, 0x2653),
    (0x267F, 0x267F),
    (0x268A, 0x268F),
    (0x2693, 0x2693),
    (0x26A1, 0x26A1),
    (0x26AA, 0x26AB),
    (0x26BD, 0x26BE),
    (0x26C4, 0x26C5),
    (0x26CE, 0x26CE),
    (0x26D4, 0x26D4),
    (0x26EA, 0x26EA),
    (0x26F2, 0x26F3),
    (0x26F5, 0x26F5),
    (0x26FA, 0x26FA),
    (0x26FD, 0x26FD),
    (0x2705, 0x2705),
    (0x270A, 0x270B),
    (0x2728, 0x2728),
    (0x274C, 0x274C),
    (0x274E, 0x274E),
    (0x2753, 0x2755),
    (0x2757, 0x2757),
    (0x2795, 0x2797),
    (0x27B0, 0x27B0),
    (0x27BF, 0x27BF),
    (0x2B1B, 0x2B1C),
    (0x2B50, 0x2B50),
    (0x2B55, 0x2B55),
    (0x2E80, 0x2E99),
    (0x2E9B, 0x2EF3),
    (0x2F00, 0x2FD5),
    (0x2FF0, 0x303E),
    (0x3041, 0x3096),
    (0x3099, 0x30FF),
    (0x3105, 0x312F),
    (0x3131, 0x318E),
    (0x3190, 0x31E5),
    (0x31EF, 0x321E),
    (0x3220, 0x3247),
    (0x3250, 0xA48C),
    (0xA490, 0xA4C6),
    (0xA960, 0xA97C),
    (0xAC00, 0xD7A3),
    (0xF900, 0xFAFF),
    (0xFE10, 0xFE19),
    (0xFE30, 0xFE52),
    (0xFE54, 0xFE66),
    (0xFE68, 0xFE6B),
    (0xFF01, 0xFF60),
    (0xFFE0, 0xFFE6),
    (0x16FE0, 0x16FE4),
    (0x16FF0, 0x16FF6),
    (0x17000, 0x18CD5),
    (0x18CFF, 0x18D1E),
    (0x18D80, 0x18DF2),
    (0x1AFF0, 0x1AFF3),
    (0x1AFF5, 0x1AFFB),
    (0x1AFFD, 0x1AFFE),
    (0x1B000, 0x1B122),
    (0x1B132, 0x1B132),
    (0x1B150, 0x1B152),
    (0x1B155, 0x1B155),
    (0x1B164, 0x1B167),
    (0x1B170, 0x1B2FB),
    (0x1D300, 0x1D356),
    (0x1D360, 0x1D376),
    (0x1F004, 0x1F004),
    (0x1F0CF, 0x1F0CF),
    (0x1F18E, 0x1F18E),
    (0x1F191, 0x1F19A),
    (0x1F200, 0x1F202),
    (0x1F210, 0x1F23B),
    (0x1F240, 0x1F248),
    (0x1F250, 0x1F251),
    (0x1F260, 0x1F265),
    (0x1F300, 0x1F320),
    (0x1F32D, 0x1F335),
    (0x1F337, 0x1F37C),
    (0x1F37E, 0x1F393),
    (0x1F3A0, 0x1F3CA),
    (0x1F3CF, 0x1F3D3),
    (0x1F3E0, 0x1F3F0),
    (0x1F3F4, 0x1F3F4),
    (0x1F3F8, 0x1F43E),
    (0x1F440, 0x1F440),
    (0x1F442, 0x1F4FC),
    (0x1F4FF, 0x1F53D),
    (0x1F54B, 0x1F54E),
    (0x1F550, 0x1F567),
    (0x1F57A, 0x1F57A),
    (0x1F595, 0x1F596),
    (0x1F5A4, 0x1F5A4),
    (0x1F5FB, 0x1F64F),
    (0x1F680, 0x1F6C5),
    (0x1F6CC, 0x1F6CC),
    (0x1F6D0, 0x1F6D2),
    (0x1F6D5, 0x1F6D8),
    (0x1F6DC, 0x1F6DF),
    (0x1F6EB, 0x1F6EC),
    (0x1F6F4, 0x1F6FC),
    (0x1F7E0, 0x1F7EB),
    (0x1F7F0, 0x1F7F0),
    (0x1F90C, 0x1F93A),
    (0x1F93C, 0x1F945),
    (0x1F947, 0x1F9FF),
    (0x1FA70, 0x1FA7C),
    (0x1FA80, 0x1FA8A),
    (0x1FA8E, 0x1FAC6),
    (0x1FAC8, 0x1FAC8),
    (0x1FACD, 0x1FADC),
    (0x1FADF, 0x1FAEA),
    (0x1FAEF, 0x1FAF8),
    (0x20000, 0x2FFFD),
    (0x30000, 0x3FFFD),
];

/// `strnatcasecmp()`: runs of digits compare as numbers, whitespace is skipped and ASCII letters
/// compare without case, byte by byte. What `sortBy(…, SORT_NATURAL | SORT_FLAG_CASE)` orders with.
#[must_use]
pub fn natural_case_cmp(left: &str, right: &str) -> Ordering {
    let (left, right) = (left.as_bytes(), right.as_bytes());
    if left.is_empty() || right.is_empty() {
        return left.len().cmp(&right.len());
    }
    // Only the zeros that open the string are padding: further on, `1.010` is below `1.9`.
    let (mut at_left, mut at_right) = (past_zeros(left), past_zeros(right));

    loop {
        at_left = past_whitespace(left, at_left);
        at_right = past_whitespace(right, at_right);
        let (from_left, from_right) = (byte_at(left, at_left), byte_at(right, at_right));
        if from_left.is_ascii_digit() && from_right.is_ascii_digit() {
            let run_left = digits_from(left, at_left);
            let run_right = digits_from(right, at_right);
            // A run that starts with 0 is a fraction: the first different digit decides. Otherwise
            // the longer run is the larger number.
            let by_digit = run_left.cmp(run_right);
            let order = if from_left == b'0' || from_right == b'0' {
                by_digit
            } else {
                run_left.len().cmp(&run_right.len()).then(by_digit)
            };
            if order.is_ne() {
                return order;
            }
            at_left += run_left.len();
            at_right += run_right.len();
            if at_left == left.len() || at_right == right.len() {
                return (at_left < left.len()).cmp(&(at_right < right.len()));
            }
        }

        let order = byte_at(left, at_left)
            .to_ascii_uppercase()
            .cmp(&byte_at(right, at_right).to_ascii_uppercase());
        if order.is_ne() {
            return order;
        }
        at_left += 1;
        at_right += 1;
        if at_left >= left.len() || at_right >= right.len() {
            return (at_left < left.len()).cmp(&(at_right < right.len()));
        }
    }
}

fn past_zeros(text: &[u8]) -> usize {
    let mut at = 0;
    while byte_at(text, at) == b'0' && byte_at(text, at + 1).is_ascii_digit() {
        at += 1;
    }
    at
}

fn past_whitespace(text: &[u8], mut at: usize) -> usize {
    while matches!(byte_at(text, at), b' ' | 9..=13) {
        at += 1;
    }
    at
}

/// The byte at `at`, or the NUL that ends a C string.
fn byte_at(text: &[u8], at: usize) -> u8 {
    text.get(at).copied().unwrap_or(0)
}

fn digits_from(text: &[u8], at: usize) -> &[u8] {
    let rest = text.get(at..).unwrap_or_default();
    &rest[..rest.iter().take_while(|byte| byte.is_ascii_digit()).count()]
}

#[cfg(test)]
mod tests {
    use super::{limit, rawurldecode, slug, strip_tags, title};
    use crate::support::transliterations::TRANSLITERATIONS;

    #[test]
    fn strip_tags_keeps_the_text_between_tags() {
        assert_eq!(strip_tags("<positive>+ 500 EUR</positive>"), "+ 500 EUR");
        assert_eq!(strip_tags("Paid to <strong>Ana</strong>"), "Paid to Ana");
        assert_eq!(strip_tags("a < b and c > d"), "a < b and c > d");
        assert_eq!(strip_tags("<a title=\"x > y\">link</a>"), "link");
        assert_eq!(strip_tags("one<!-- note -->two"), "onetwo");
        assert_eq!(strip_tags("cut <b"), "cut ");
        assert_eq!(strip_tags("<<b>>x"), "x");
    }

    #[test]
    fn limits_as_laravel_does() {
        assert_eq!(limit("Groceries", 60, "…"), "Groceries");
        assert_eq!(
            limit("15/06 12/06 Pago Con Tarjeta En Discos, Libros", 40, "…"),
            "15/06 12/06 Pago Con Tarjeta En Discos,…"
        );
        assert_eq!(limit("日本語の文字", 4, "…"), "日本…");
        assert_eq!(limit("🚀🚀🚀", 4, "…"), "🚀🚀…");
    }

    #[test]
    fn decodes_as_rawurldecode_does() {
        assert_eq!(rawurldecode("getting%2Dstarted+x%2"), "getting-started+x%2");
        assert_eq!(rawurldecode("%C3%B1%zz%"), "ñ%zz%");
    }

    #[test]
    fn slugs_as_laravel_does() {
        assert_eq!(slug("¿Cómo funciona «esto»? · Ñandú"), "como-funciona-esto-nandu");
        assert_eq!(slug("  Spaces_and__under @ home!! "), "spaces-and-under-at-home");
        assert_eq!(slug("Œuvre Straße 2³"), "oeuvre-strasse-23");
        assert_eq!(slug("!!!"), "");
        assert_eq!(
            slug("Income–Expenses—2020 → Привет\u{85}мир"),
            "income-expenses-2020-privetmir"
        );
        assert!(TRANSLITERATIONS.windows(2).all(|pair| pair[0].0 < pair[1].0));
    }

    #[test]
    fn titles_as_mbstring_does() {
        assert_eq!(title("pago con tarjeta en pc's"), "Pago Con Tarjeta En Pc's");
        assert_eq!(title("JUAN pérez 1st"), "Juan Pérez 1St");
        assert_eq!(
            title("amazon.es o.k a·b ǆx ßa ﬁn 日本abc e\u{301}clair x:y"),
            "Amazon.es O.k A·b ǅx Ssa Fin 日本Abc E\u{301}clair X:y"
        );
        assert_eq!(title("ΟΔΟΣ ΟΔΟΣ ΣΑΣΑ"), "Οδος Οδος Σασα");
    }
}
