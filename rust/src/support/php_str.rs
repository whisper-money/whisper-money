//! PHP's and Laravel's string helpers whose output Rust must match character for character.

use std::sync::LazyLock;

use regex::Regex;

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

/// `trim()` with its default characters, narrower than Rust's Unicode whitespace.
#[must_use]
pub fn trim(value: &str) -> &str {
    value.trim_matches(PHP_WHITESPACE)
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
///
/// Partial: the transliteration covers Latin-1, Latin Extended-A and B and the euro sign; a letter
/// of another script, which `Str::ascii` would spell in Latin, is dropped.
#[must_use]
pub fn slug(title: &str) -> String {
    let mut ascii = String::with_capacity(title.len());
    for character in title.chars() {
        if character.is_ascii() {
            ascii.push(character);
        } else if character.is_whitespace() {
            ascii.push(' ');
        } else if let Ok(found) = TRANSLITERATIONS.binary_search_by_key(&character, |(from, _)| *from) {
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

/// What `Str::ascii($character, 'en')` spells each non-ASCII letter or digit as, lowercased and
/// only where that leaves letters or digits, sorted by character.
const TRANSLITERATIONS: &[(char, &str)] = &[
    ('¢', "c"),
    ('£', "ps"),
    ('¥', "yen"),
    ('ª', "a"),
    ('²', "2"),
    ('³', "3"),
    ('¹', "1"),
    ('º', "o"),
    ('À', "a"),
    ('Á', "a"),
    ('Â', "a"),
    ('Ã', "a"),
    ('Ä', "a"),
    ('Å', "a"),
    ('Æ', "ae"),
    ('Ç', "c"),
    ('È', "e"),
    ('É', "e"),
    ('Ê', "e"),
    ('Ë', "e"),
    ('Ì', "i"),
    ('Í', "i"),
    ('Î', "i"),
    ('Ï', "i"),
    ('Ð', "d"),
    ('Ñ', "n"),
    ('Ò', "o"),
    ('Ó', "o"),
    ('Ô', "o"),
    ('Õ', "o"),
    ('Ö', "o"),
    ('Ø', "o"),
    ('Ù', "u"),
    ('Ú', "u"),
    ('Û', "u"),
    ('Ü', "u"),
    ('Ý', "y"),
    ('Þ', "th"),
    ('ß', "ss"),
    ('à', "a"),
    ('á', "a"),
    ('â', "a"),
    ('ã', "a"),
    ('ä', "a"),
    ('å', "a"),
    ('æ', "ae"),
    ('ç', "c"),
    ('è', "e"),
    ('é', "e"),
    ('ê', "e"),
    ('ë', "e"),
    ('ì', "i"),
    ('í', "i"),
    ('î', "i"),
    ('ï', "i"),
    ('ð', "d"),
    ('ñ', "n"),
    ('ò', "o"),
    ('ó', "o"),
    ('ô', "o"),
    ('õ', "o"),
    ('ö', "o"),
    ('ø', "o"),
    ('ù', "u"),
    ('ú', "u"),
    ('û', "u"),
    ('ü', "u"),
    ('ý', "y"),
    ('þ', "th"),
    ('ÿ', "y"),
    ('Ā', "a"),
    ('ā', "a"),
    ('Ă', "a"),
    ('ă', "a"),
    ('Ą', "a"),
    ('ą', "a"),
    ('Ć', "c"),
    ('ć', "c"),
    ('Ĉ', "c"),
    ('ĉ', "c"),
    ('Ċ', "c"),
    ('ċ', "c"),
    ('Č', "c"),
    ('č', "c"),
    ('Ď', "d"),
    ('ď', "d"),
    ('Đ', "d"),
    ('đ', "d"),
    ('Ē', "e"),
    ('ē', "e"),
    ('Ĕ', "e"),
    ('ĕ', "e"),
    ('Ė', "e"),
    ('ė', "e"),
    ('Ę', "e"),
    ('ę', "e"),
    ('Ě', "e"),
    ('ě', "e"),
    ('Ĝ', "g"),
    ('ĝ', "g"),
    ('Ğ', "g"),
    ('ğ', "g"),
    ('Ġ', "g"),
    ('ġ', "g"),
    ('Ģ', "g"),
    ('ģ', "g"),
    ('Ĥ', "h"),
    ('ĥ', "h"),
    ('Ħ', "h"),
    ('ħ', "h"),
    ('Ĩ', "i"),
    ('ĩ', "i"),
    ('Ī', "i"),
    ('ī', "i"),
    ('Ĭ', "i"),
    ('ĭ', "i"),
    ('Į', "i"),
    ('į', "i"),
    ('İ', "i"),
    ('ı', "i"),
    ('Ĳ', "ij"),
    ('ĳ', "ij"),
    ('Ĵ', "j"),
    ('ĵ', "j"),
    ('Ķ', "k"),
    ('ķ', "k"),
    ('ĸ', "k"),
    ('Ĺ', "l"),
    ('ĺ', "l"),
    ('Ļ', "l"),
    ('ļ', "l"),
    ('Ľ', "l"),
    ('ľ', "l"),
    ('Ŀ', "l"),
    ('ŀ', "l"),
    ('Ł', "l"),
    ('ł', "l"),
    ('Ń', "n"),
    ('ń', "n"),
    ('Ņ', "n"),
    ('ņ', "n"),
    ('Ň', "n"),
    ('ň', "n"),
    ('ŉ', "n"),
    ('Ŋ', "n"),
    ('ŋ', "n"),
    ('Ō', "o"),
    ('ō', "o"),
    ('Ŏ', "o"),
    ('ŏ', "o"),
    ('Ő', "o"),
    ('ő', "o"),
    ('Œ', "oe"),
    ('œ', "oe"),
    ('Ŕ', "r"),
    ('ŕ', "r"),
    ('Ŗ', "r"),
    ('ŗ', "r"),
    ('Ř', "r"),
    ('ř', "r"),
    ('Ś', "s"),
    ('ś', "s"),
    ('Ŝ', "s"),
    ('ŝ', "s"),
    ('Ş', "s"),
    ('ş', "s"),
    ('Š', "s"),
    ('š', "s"),
    ('Ţ', "t"),
    ('ţ', "t"),
    ('Ť', "t"),
    ('ť', "t"),
    ('Ŧ', "t"),
    ('ŧ', "t"),
    ('Ũ', "u"),
    ('ũ', "u"),
    ('Ū', "u"),
    ('ū', "u"),
    ('Ŭ', "u"),
    ('ŭ', "u"),
    ('Ů', "u"),
    ('ů', "u"),
    ('Ű', "u"),
    ('ű', "u"),
    ('Ų', "u"),
    ('ų', "u"),
    ('Ŵ', "w"),
    ('ŵ', "w"),
    ('Ŷ', "y"),
    ('ŷ', "y"),
    ('Ÿ', "y"),
    ('Ź', "z"),
    ('ź', "z"),
    ('Ż', "z"),
    ('ż', "z"),
    ('Ž', "z"),
    ('ž', "z"),
    ('ſ', "s"),
    ('Ɓ', "b"),
    ('Ə', "e"),
    ('ƒ', "f"),
    ('Ɨ', "i"),
    ('ƚ', "l"),
    ('Ɵ', "o"),
    ('Ơ', "o"),
    ('ơ', "o"),
    ('Ư', "u"),
    ('ư', "u"),
    ('Ʊ', "u"),
    ('Ƶ', "z"),
    ('ƶ', "z"),
    ('Ǉ', "lj"),
    ('ǈ', "lj"),
    ('ǉ', "lj"),
    ('Ǌ', "nj"),
    ('ǋ', "nj"),
    ('ǌ', "nj"),
    ('Ǎ', "a"),
    ('ǎ', "a"),
    ('Ǐ', "i"),
    ('ǐ', "i"),
    ('Ǒ', "o"),
    ('ǒ', "o"),
    ('Ǔ', "u"),
    ('ǔ', "u"),
    ('Ǖ', "u"),
    ('ǖ', "u"),
    ('Ǘ', "u"),
    ('ǘ', "u"),
    ('Ǚ', "u"),
    ('ǚ', "u"),
    ('Ǜ', "u"),
    ('ǜ', "u"),
    ('Ǫ', "o"),
    ('ǫ', "o"),
    ('ǰ', "j"),
    ('Ǳ', "dz"),
    ('ǲ', "dz"),
    ('ǳ', "dz"),
    ('Ǹ', "n"),
    ('ǹ', "n"),
    ('Ǻ', "a"),
    ('ǻ', "a"),
    ('Ǽ', "ae"),
    ('ǽ', "ae"),
    ('Ǿ', "o"),
    ('ǿ', "o"),
    ('Ș', "s"),
    ('ș', "s"),
    ('Ț', "t"),
    ('ț', "t"),
    ('Ȧ', "a"),
    ('ȧ', "a"),
    ('Ȩ', "e"),
    ('ȩ', "e"),
    ('Ȯ', "o"),
    ('ȯ', "o"),
    ('Ȳ', "y"),
    ('ȳ', "y"),
    ('ȸ', "db"),
    ('ȹ', "qp"),
    ('Ⱥ', "a"),
    ('Ȼ', "c"),
    ('ȼ', "c"),
    ('Ƚ', "l"),
    ('Ⱦ', "t"),
    ('Ʉ', "u"),
    ('Ɇ', "e"),
    ('ɇ', "e"),
    ('Ɉ', "j"),
    ('ɉ', "j"),
    ('Ɏ', "y"),
    ('ɏ', "y"),
    ('€', "eur"),
];

const PHP_WHITESPACE: [char; 6] = [' ', '\t', '\n', '\r', '\0', '\x0B'];

/// `Str::limit($value, $limit, $end)`: the text cut to `limit` display columns (`mb_strwidth`, a wide
/// East Asian character counting two), trailing whitespace dropped and `end` appended, or the text
/// itself when it fits.
#[must_use]
pub fn limit(value: &str, limit: usize, end: &str) -> String {
    if value.chars().map(width).sum::<usize>() <= limit {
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

    format!("{}{end}", cut.trim_end_matches(PHP_WHITESPACE))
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

#[cfg(test)]
mod tests {
    use super::{TRANSLITERATIONS, limit, slug, title};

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
    fn slugs_as_laravel_does() {
        assert_eq!(slug("¿Cómo funciona «esto»? · Ñandú"), "como-funciona-esto-nandu");
        assert_eq!(slug("  Spaces_and__under @ home!! "), "spaces-and-under-at-home");
        assert_eq!(slug("Œuvre Straße 2³"), "oeuvre-strasse-23");
        assert_eq!(slug("!!!"), "");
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
