//! PHP's `strip_tags()` and `html_entity_decode()`, as Laravel's markdown mail runs them over the
//! text part.

use super::html_entities::ENTITIES;

/// `strip_tags($html)`: every tag, comment and processing instruction dropped. As PHP, a `<`
/// followed by whitespace is text, a `>` inside a quoted attribute doesn't close the tag, a comment
/// runs to the first `>` after `--`, and a tag left open swallows the rest.
#[must_use]
pub fn strip_tags(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut characters = html.chars().peekable();
    while let Some(character) = characters.next() {
        if character != '<' || characters.peek().is_none_or(|next| next.is_whitespace()) {
            out.push(character);
            continue;
        }
        let mut inside = String::new();
        let mut quote: Option<char> = None;
        for character in characters.by_ref() {
            let comment = inside.starts_with("!--");
            match (quote, character) {
                (None, '>') if !comment || inside.ends_with("--") => break,
                (None, '"' | '\'') if !comment => quote = Some(character),
                (Some(open), _) if character == open => quote = None,
                _ => {}
            }
            inside.push(character);
        }
    }

    out
}

/// `html_entity_decode($text, ENT_QUOTES | ENT_HTML401, 'UTF-8')`: numeric references, and the
/// named ones listed below; an unknown name stays as written.
#[must_use]
pub fn html_entity_decode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('&') {
        out.push_str(&rest[..start]);
        rest = &rest[start..];
        match rest[1..]
            .find(';')
            .filter(|end| *end <= 32)
            .and_then(|end| decode(&rest[1..=end]).map(|decoded| (decoded, end)))
        {
            Some((decoded, end)) => {
                out.push(decoded);
                rest = &rest[end + 2..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);

    out
}

fn decode(reference: &str) -> Option<char> {
    let Some(number) = reference.strip_prefix('#') else {
        return ENTITIES
            .binary_search_by(|(name, _)| name.cmp(&reference))
            .ok()
            .map(|at| ENTITIES[at].1);
    };
    let (digits, radix) = match number.strip_prefix(['x', 'X']) {
        Some(hex) => (hex, 16),
        None => (number, 10),
    };
    // `from_str_radix` would take a leading `+`, which PHP leaves as written.
    if !digits.chars().all(|digit| digit.is_digit(radix)) {
        return None;
    }
    let code = u32::from_str_radix(digits, radix).ok()?;
    // HTML 4.01 leaves a reference to a control character as written; `char` refuses surrogates.
    let allowed = matches!(code, 9 | 10 | 13 | 0x20..=0x7E | 0xA0..);

    char::from_u32(code).filter(|_| allowed)
}

#[cfg(test)]
mod tests {
    use super::{html_entity_decode, strip_tags};

    #[test]
    fn strips_tags_but_keeps_a_lone_less_than() {
        // Each as PHP strips it.
        for (html, text) in [
            ("a <b title=\"x>y\">bold</b> < 5 <!-- c -->", "a bold < 5 "),
            ("1<2 and 3>2", "12"),
            ("<3 love", ""),
            ("a<\nb>c", "a<\nb>c"),
            ("q '<i>' \"<u>\"", "q '' \"\""),
            ("x<?php echo 1 ?>y", "xy"),
            ("<!-- a > b -->x", "x"),
            ("a <!-->b", "a b"),
        ] {
            assert_eq!(strip_tags(html), text, "{html}");
        }
    }

    #[test]
    fn decodes_numeric_and_named_references() {
        assert_eq!(
            html_entity_decode("Tom &#38; &lt;Jerry&gt; &#x2A; &bogus; &"),
            "Tom & <Jerry> * &bogus; &"
        );
    }
}
