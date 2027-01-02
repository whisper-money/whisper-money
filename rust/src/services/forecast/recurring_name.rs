//! A merchant's name out of what the bank calls its payments.

use std::collections::HashSet;
use std::sync::LazyLock;

use regex::Regex;

use crate::services::description_tokenizer;
use crate::services::forecast::recurring_matcher::GENERIC_WORDS;

const MAX_WORDS: usize = 3;

/// Short words that link others or belong to a web address.
const FILLER_WORDS: [&str; 12] = [
    "com", "www", "net", "org", "del", "las", "los", "por", "con", "the", "and", "for",
];

static DOMAIN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)([\p{L}\p{N}-]{3,})\.(?:com|net|org|es|eu|fr|uk|io|app|ai|co|me|tv|dev)\b").expect("a pattern")
});

/// The name the texts suggest, the latest first: the words they all share, or the merchant's in the
/// latest. `None` when none of its words tells who is paid.
pub(super) fn readable_name(texts: &[&str]) -> Option<String> {
    let (latest, others) = texts.split_first()?;
    let others: Vec<HashSet<String>> = others
        .iter()
        .map(|text| words(text).into_iter().map(str::to_lowercase).collect())
        .collect();
    let mut chosen = words(latest);
    if !others.is_empty() {
        chosen.retain(|word| others.iter().all(|other| other.contains(&word.to_lowercase())));
    }
    if others.is_empty() || chosen.is_empty() {
        chosen = words(merchant_part(latest));
    }
    if chosen.is_empty() {
        chosen = words(latest);
    }

    (!chosen.is_empty()).then(|| {
        chosen
            .into_iter()
            .take(MAX_WORDS)
            .map(capitalized)
            .collect::<Vec<_>>()
            .join(" ")
    })
}

/// The part of a card payment's text before the city or the product: the name in a web address, or
/// what comes before an asterisk, unless that is only who processes the payment.
fn merchant_part(text: &str) -> &str {
    if let Some(domain) = DOMAIN.captures(text).and_then(|found| found.get(1)) {
        return domain.as_str();
    }

    match text.split_once('*') {
        Some((before, after)) if words(before).is_empty() => after,
        Some((before, after)) if after.starts_with(' ') => before,
        _ => text,
    }
}

/// The words that may tell who is paid.
fn words(text: &str) -> Vec<&str> {
    text.split(|letter: char| !letter.is_alphanumeric())
        .filter(|word| {
            let lowercase = word.to_lowercase();
            !GENERIC_WORDS.contains(&lowercase.as_str())
                && !FILLER_WORDS.contains(&lowercase.as_str())
                && !description_tokenizer::stable_tokens(word).is_empty()
        })
        .collect()
}

/// "ACME" and "acme" as "Acme"; a word that mixes cases stays as it is.
fn capitalized(word: &str) -> String {
    let (lower, upper) = (word.to_lowercase(), word.to_uppercase());
    if word != lower && word != upper {
        return word.to_owned();
    }
    let mut letters = lower.chars();

    letters
        .next()
        .map_or_else(String::new, |first| first.to_uppercase().chain(letters).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_merchant_is_told_from_the_rest_of_the_text() {
        for (texts, name) in [
            (
                &["Pago en ACMEAPP.COM CITY US", "Pago en ACMEAPP* TRIAL OVER"][..],
                Some("Acmeapp"),
            ),
            (&["Pago en ACMEAPP.COM CITY US"], Some("Acmeapp")),
            (&["Pago en ACMEAPP* TRIAL OVER"], Some("Acmeapp")),
            (&["Compra PAYPAL *ACMEMUSIC 402935"], Some("Acmemusic")),
            (&["Recibo ACME ENERGIA DEL NORTE SA"], Some("Acme Energia Norte")),
            (&["Cuota gimnasio", "ACME SPORT"], Some("Gimnasio")),
            (&["AcmeTube"], Some("AcmeTube")),
            (&["Pago con tarjeta 1234"], None),
        ] {
            assert_eq!(readable_name(texts).as_deref(), name, "{texts:?}");
        }
    }
}
