//! `App\Services\Banking\TransactionDescriptionFormatter` and its formatters, plus
//! `TransactionCounterpartyExtractor`: what a bank transaction is called once imported, and who
//! is on the other side of it.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

use crate::support::php_str::trim;

/// A description as the sync stores it: the formatted text, and the bank's own when it differs.
#[derive(Debug, PartialEq, Eq)]
pub struct Description {
    pub description: String,
    pub original_description: Option<String>,
}

/// The description of a transaction of `bank_name`'s. A formatter keyed on the description's own
/// shape is tried before one that guesses from the bank, and the first that matches wins.
#[must_use]
pub fn format(description: &str, bank_name: Option<&str>) -> Description {
    let formatted = if description.starts_with(remittance_tag::TAG) {
        Some(remittance_tag::format(description))
    } else if bank_name.is_some_and(|name| name.to_lowercase() == "bbva") {
        Some(bbva::format(description))
    } else {
        None
    };

    match formatted {
        Some(formatted) if formatted != description => Description {
            description: formatted,
            original_description: Some(description.to_owned()),
        },
        _ => Description {
            description: description.to_owned(),
            original_description: None,
        },
    }
}

/// `Formatters\RemittanceTagFormatter`: the ISO 20022 `/TXT/` tag some banks (Bankinter, Unicaja)
/// leave in the remittance text, stripped down to the merchant or counterparty.
mod remittance_tag {
    use super::{LazyLock, Regex, trim};

    pub const TAG: &str = "/TXT/";

    /// The `D`/`H` (debe/haber) marker before the text, which only repeats the amount's sign.
    static CREDIT_DEBIT_MARKER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[DH]\|").expect("valid pattern"));
    /// A card payment's settlement date after a pipe, maybe after the purchase date glued to the
    /// merchant: `CONDIS SANT JUST DESV07/07/26|20260714`. PHP's `$` also matches before a final
    /// newline, which is kept.
    static CARD_DATES_SUFFIX: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"[\t\n\x0B\x0C\r ]*([0-9]{2}/[0-9]{2}/[0-9]{2})?\|[0-9]{8}(\n?)\z").expect("valid pattern")
    });
    static WHITESPACE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").expect("valid pattern"));

    pub fn format(description: &str) -> String {
        let text: String = description.chars().skip(TAG.chars().count()).collect();
        let text = CREDIT_DEBIT_MARKER.replace(&text, "");
        let text = CARD_DATES_SUFFIX.replace(&text, "$2");
        let text = WHITESPACE.replace_all(&text, " ");
        // The `#` marking card charges and refunds ("#RECOBRO RECIBO VISA").
        let text = trim(trim(&text).trim_start_matches('#'));

        if text.is_empty() {
            description.to_owned()
        } else {
            text.to_owned()
        }
    }
}

/// `Formatters\BbvaFormatter`: BBVA's shouted descriptions in title case, keeping acronyms, company
/// suffixes and references as they are.
mod bbva {
    use super::trim;

    const ACRONYMS: [&str; 6] = ["SEPA", "IBAN", "CPVR", "BIZUM", "ATM", "BBVA"];
    const PRESERVED_PATTERNS: [&str; 3] = ["S.A.", "S.L.", "S.L.U."];
    const STOPWORDS: [&str; 13] = [
        "de", "del", "la", "las", "los", "el", "en", "y", "a", "al", "por", "con", "para",
    ];

    pub fn format(description: &str) -> String {
        if !is_mostly_uppercase(description) {
            return description.to_owned();
        }
        let description = description.replace("//", "/");
        let description = collapse(&description);

        description
            .split('/')
            .map(|segment| format_segment(trim(segment)))
            .filter(|segment| !segment.is_empty())
            .collect::<Vec<_>>()
            .join(" / ")
    }

    fn is_mostly_uppercase(text: &str) -> bool {
        let letters = text.bytes().filter(u8::is_ascii_alphabetic).count();
        if letters == 0 {
            return false;
        }
        let uppercase = text.bytes().filter(u8::is_ascii_uppercase).count();

        #[allow(clippy::cast_precision_loss, reason = "a description's length")]
        let share = uppercase as f64 / letters as f64;
        share > 0.7
    }

    fn format_segment(segment: &str) -> String {
        if segment.is_empty() {
            return String::new();
        }

        split(segment)
            .enumerate()
            .map(|(index, word)| format_word(word, index == 0))
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn format_word(word: &str, is_first: bool) -> String {
        if word.bytes().any(|byte| byte.is_ascii_digit()) {
            return word.to_owned();
        }
        let upper = word.to_uppercase();
        for pattern in PRESERVED_PATTERNS {
            if upper == pattern.replace('.', "") || upper == pattern {
                return pattern.to_owned();
            }
        }
        if ACRONYMS.contains(&upper.as_str()) {
            return upper;
        }
        let lower = word.to_lowercase();
        if !is_first && STOPWORDS.contains(&lower.as_str()) {
            return lower;
        }

        let mut characters = lower.chars();
        characters
            .next()
            .map_or_else(String::new, |first| first.to_uppercase().chain(characters).collect())
    }

    /// PCRE's `\s` without `/u`: ASCII whitespace only.
    const fn is_space(character: char) -> bool {
        matches!(character, ' ' | '\t' | '\n' | '\x0B' | '\x0C' | '\r')
    }

    /// `preg_replace('/\s+/', ' ', $text)`.
    fn collapse(text: &str) -> String {
        let mut collapsed = String::with_capacity(text.len());
        let mut in_space = false;
        for character in text.chars() {
            if is_space(character) {
                if !in_space {
                    collapsed.push(' ');
                }
                in_space = true;
            } else {
                collapsed.push(character);
                in_space = false;
            }
        }

        collapsed
    }

    /// `preg_split('/\s+/', $text)`: empty pieces kept, as PHP keeps them.
    fn split(text: &str) -> impl Iterator<Item = &str> {
        let mut pieces = Vec::new();
        let mut start = 0;
        let mut in_space = false;
        for (position, character) in text.char_indices() {
            if is_space(character) {
                if !in_space {
                    pieces.push(&text[start..position]);
                }
                in_space = true;
            } else if in_space {
                start = position;
                in_space = false;
            }
        }
        pieces.push(if in_space { "" } else { &text[start..] });

        pieces.into_iter()
    }
}

/// `TransactionCounterpartyExtractor::fromPayload()`: the creditor's and the debtor's names,
/// cleaned up, or `None` when there is no name worth keeping.
#[must_use]
pub fn counterparties(data: &Value) -> (Option<String>, Option<String>) {
    (name(&data["creditor"]["name"]), name(&data["debtor"]["name"]))
}

static NAME_SEPARATORS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[;\s]+").expect("valid pattern"));
static LETTER_OR_DIGIT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\p{L}\p{N}]").expect("valid pattern"));

fn name(value: &Value) -> Option<String> {
    let name = NAME_SEPARATORS.replace_all(trim(value.as_str()?), " ");
    let name = trim(&name);
    if !LETTER_OR_DIGIT.is_match(name) {
        return None;
    }

    Some(name.chars().take(255).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_remittance_tag_and_the_card_dates_are_stripped() {
        assert_eq!(
            format("/TXT/D|CONDIS SANT JUST DESV07/07/26|20260714", None).description,
            "CONDIS SANT JUST DESV"
        );
        assert_eq!(
            format("/TXT/H|#RECOBRO RECIBO VISA", None).description,
            "RECOBRO RECIBO VISA"
        );
        assert_eq!(format("/TXT/", None).original_description, None);
    }

    #[test]
    fn bbva_shouts_are_title_cased() {
        let formatted = format("TRANSFERENCIA DE  BIZUM//PAGO S.L. 1234", Some("BBVA"));

        assert_eq!(formatted.description, "Transferencia de BIZUM / Pago S.L. 1234");
        assert_eq!(
            formatted.original_description.as_deref(),
            Some("TRANSFERENCIA DE  BIZUM//PAGO S.L. 1234")
        );
        assert_eq!(format("Already fine", Some("bbva")).original_description, None);
    }

    #[test]
    fn a_name_needs_a_letter_or_a_digit() {
        let data = serde_json::json!({"creditor": {"name": "  ACME;; Ltd \n"}, "debtor": {"name": " ; - "}});

        assert_eq!(counterparties(&data), (Some("ACME Ltd".to_owned()), None));
    }
}
