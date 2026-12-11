//! Numbers and amounts written in a reader's region, as PHP's `intl` writes them
//! (`App\Support\Figures` and `Money::formatIn()` for whole amounts).
//!
//! There is no ICU here, so the region's symbols come from a table generated from PHP's own
//! `intl`, checked against it for every value a shared card can print. A region the table doesn't
//! know is written as `en-US`.

use crate::support::money::to_major;

/// A whole number, grouped as the region groups it (`Figures::count()`).
#[must_use]
pub fn count(value: i64, locale: &str) -> String {
    let symbols = Symbols::of(locale);
    let sign = if value < 0 { "-" } else { "" };

    format!("{sign}{}", symbols.grouped(value.unsigned_abs(), false))
}

/// A whole percentage, with the narrow space Spanish and French put before the sign
/// (`Figures::percent($value, $locale, decimals: 0)`).
#[must_use]
#[allow(clippy::cast_possible_truncation, reason = "a percentage, rounded to a whole")]
pub fn whole_percent(value: f64, locale: &str) -> String {
    let separator = if matches!(locale.get(..2), Some("es" | "fr")) {
        "\u{202F}"
    } else {
        ""
    };

    format!("{}{separator}%", count(value.round_ties_even() as i64, locale))
}

/// A non-negative amount in minor units as a whole sum of money in the region's style, every space
/// narrowed to U+202F (`Money::formatIn($minor, $currency, $locale, decimals: 0)`).
#[must_use]
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a non-negative amount, rounded to a whole"
)]
pub fn whole_money(minor: i64, currency: &str, locale: &str) -> String {
    let symbols = Symbols::of(locale);
    let major = to_major(minor, currency).round_ties_even().max(0.0) as u64;
    let (prefix, suffix) = CURRENCIES
        .iter()
        .find(|(code, money, ..)| *code == symbols.locale && *money == currency)
        .map_or(("", currency), |(_, _, prefix, suffix)| (*prefix, *suffix));

    format!("{prefix}{}{suffix}", symbols.grouped(major, true))
}

struct Symbols {
    locale: &'static str,
    zero: char,
    group: &'static str,
    indian: bool,
    minimum_grouping: usize,
}

impl Symbols {
    fn of(locale: &str) -> Self {
        let (locale, zero, group, indian, minimum_grouping) = NUMBERS
            .iter()
            .find(|row| row.0 == locale)
            .or_else(|| NUMBERS.iter().find(|row| row.0 == "en-US"))
            .copied()
            .unwrap_or(("en-US", '0', ",", false, 1));

        Self {
            locale,
            zero,
            group,
            indian,
            minimum_grouping,
        }
    }

    fn grouped(&self, value: u64, for_money: bool) -> String {
        let digits = value.to_string();
        let group = if for_money && self.group.chars().all(char::is_whitespace) {
            "\u{202F}"
        } else {
            self.group
        };
        let mut parts = Vec::new();
        if digits.len() < 4 || (digits.len() == 4 && self.minimum_grouping == 2) {
            parts.push(digits.as_str());
        } else {
            let (mut rest, last) = digits.split_at(digits.len() - 3);
            parts.push(last);
            let size = if self.indian { 2 } else { 3 };
            while !rest.is_empty() {
                let (head, tail) = rest.split_at(rest.len().saturating_sub(size));
                parts.push(tail);
                rest = head;
            }
            parts.reverse();
        }

        parts
            .join(group)
            .chars()
            .map(|character| match character.to_digit(10) {
                Some(digit) => char::from_u32(u32::from(self.zero) + digit).unwrap_or(character),
                None => character,
            })
            .collect()
    }
}

// Generated from PHP's intl (ICU 78.2): locale, zero digit, group separator, Indian grouping, minimum grouping digits.
#[rustfmt::skip]
static NUMBERS: [(&str, char, &str, bool, usize); 43] = [
    ("ar-KW", '٠', "٬", false, 1),
    ("ar-SA", '٠', "٬", false, 1),
    ("cs-CZ", '0', "\u{A0}", false, 1),
    ("da-DK", '0', ".", false, 1),
    ("de-CH", '0', "'", false, 1),
    ("de-DE", '0', ".", false, 1),
    ("en-AU", '0', ",", false, 1),
    ("en-CA", '0', ",", false, 1),
    ("en-GB", '0', ",", false, 1),
    ("en-GH", '0', ",", false, 1),
    ("en-IE", '0', ",", false, 1),
    ("en-IN", '0', ",", true, 1),
    ("en-NG", '0', ",", false, 1),
    ("en-NZ", '0', ",", false, 1),
    ("en-PK", '0', ",", false, 1),
    ("en-SG", '0', ",", false, 1),
    ("en-US", '0', ",", false, 1),
    ("es-419", '0', ",", false, 1),
    ("es-AR", '0', ".", false, 1),
    ("es-BO", '0', ".", false, 1),
    ("es-CL", '0', ".", false, 1),
    ("es-CO", '0', ".", false, 1),
    ("es-DO", '0', ",", false, 1),
    ("es-ES", '0', ".", false, 1),
    ("es-GT", '0', ",", false, 1),
    ("es-HN", '0', ",", false, 1),
    ("es-MX", '0', ",", false, 1),
    ("es-PE", '0', ",", false, 1),
    ("es-PY", '0', ".", false, 1),
    ("es-UY", '0', ".", false, 1),
    ("es-VE", '0', ".", false, 1),
    ("fr-CA", '0', "\u{A0}", false, 1),
    ("fr-FR", '0', "\u{202F}", false, 1),
    ("it-IT", '0', ".", false, 1),
    ("ja-JP", '0', ",", false, 1),
    ("nl-NL", '0', ".", false, 1),
    ("pt-BR", '0', ".", false, 1),
    ("pt-PT", '0', "\u{A0}", false, 1),
    ("sr-RS", '0', ".", false, 1),
    ("sv-SE", '0', "\u{A0}", false, 1),
    ("th-TH", '0', ",", false, 1),
    ("zh-CN", '0', ",", false, 1),
    ("zh-HK", '0', ",", false, 1),
];

// Generated likewise: the text around a whole amount, after PHP's `\s` to U+202F replacement.
#[rustfmt::skip]
static CURRENCIES: [(&str, &str, &str, &str); 301] = [
    ("ar-KW", "USD", "\u{200F}", "\u{202F}US$"),
    ("ar-KW", "EUR", "\u{200F}", "\u{202F}€"),
    ("ar-KW", "MXN", "\u{200F}", "\u{202F}MX$"),
    ("ar-KW", "COP", "\u{200F}", "\u{202F}COP"),
    ("ar-KW", "ARS", "\u{200F}", "\u{202F}ARS"),
    ("ar-KW", "PEN", "\u{200F}", "\u{202F}PEN"),
    ("ar-KW", "CLP", "\u{200F}", "\u{202F}CLP"),
    ("ar-SA", "USD", "\u{200F}", "\u{202F}US$"),
    ("ar-SA", "EUR", "\u{200F}", "\u{202F}€"),
    ("ar-SA", "MXN", "\u{200F}", "\u{202F}MX$"),
    ("ar-SA", "COP", "\u{200F}", "\u{202F}COP"),
    ("ar-SA", "ARS", "\u{200F}", "\u{202F}ARS"),
    ("ar-SA", "PEN", "\u{200F}", "\u{202F}PEN"),
    ("ar-SA", "CLP", "\u{200F}", "\u{202F}CLP"),
    ("cs-CZ", "USD", "", "\u{202F}US$"),
    ("cs-CZ", "EUR", "", "\u{202F}€"),
    ("cs-CZ", "MXN", "", "\u{202F}MX$"),
    ("cs-CZ", "COP", "", "\u{202F}COP"),
    ("cs-CZ", "ARS", "", "\u{202F}ARS"),
    ("cs-CZ", "PEN", "", "\u{202F}PEN"),
    ("cs-CZ", "CLP", "", "\u{202F}CLP"),
    ("da-DK", "USD", "", "\u{202F}US$"),
    ("da-DK", "EUR", "", "\u{202F}€"),
    ("da-DK", "MXN", "", "\u{202F}MX$"),
    ("da-DK", "COP", "", "\u{202F}COP"),
    ("da-DK", "ARS", "", "\u{202F}ARS"),
    ("da-DK", "PEN", "", "\u{202F}PEN"),
    ("da-DK", "CLP", "", "\u{202F}CLP"),
    ("de-CH", "USD", "$\u{202F}", ""),
    ("de-CH", "EUR", "EUR\u{202F}", ""),
    ("de-CH", "MXN", "MX$\u{202F}", ""),
    ("de-CH", "COP", "COP\u{202F}", ""),
    ("de-CH", "ARS", "ARS\u{202F}", ""),
    ("de-CH", "PEN", "PEN\u{202F}", ""),
    ("de-CH", "CLP", "CLP\u{202F}", ""),
    ("de-DE", "USD", "", "\u{202F}$"),
    ("de-DE", "EUR", "", "\u{202F}€"),
    ("de-DE", "MXN", "", "\u{202F}MX$"),
    ("de-DE", "COP", "", "\u{202F}COP"),
    ("de-DE", "ARS", "", "\u{202F}ARS"),
    ("de-DE", "PEN", "", "\u{202F}PEN"),
    ("de-DE", "CLP", "", "\u{202F}CLP"),
    ("en-AU", "USD", "USD\u{202F}", ""),
    ("en-AU", "EUR", "EUR\u{202F}", ""),
    ("en-AU", "MXN", "MXN\u{202F}", ""),
    ("en-AU", "COP", "COP\u{202F}", ""),
    ("en-AU", "ARS", "ARS\u{202F}", ""),
    ("en-AU", "PEN", "PEN\u{202F}", ""),
    ("en-AU", "CLP", "CLP\u{202F}", ""),
    ("en-CA", "USD", "US$", ""),
    ("en-CA", "EUR", "€", ""),
    ("en-CA", "MXN", "MX$", ""),
    ("en-CA", "COP", "COP\u{202F}", ""),
    ("en-CA", "ARS", "ARS\u{202F}", ""),
    ("en-CA", "PEN", "PEN\u{202F}", ""),
    ("en-CA", "CLP", "CLP\u{202F}", ""),
    ("en-GB", "USD", "US$", ""),
    ("en-GB", "EUR", "€", ""),
    ("en-GB", "MXN", "MX$", ""),
    ("en-GB", "COP", "COP\u{202F}", ""),
    ("en-GB", "ARS", "ARS\u{202F}", ""),
    ("en-GB", "PEN", "PEN\u{202F}", ""),
    ("en-GB", "CLP", "CLP\u{202F}", ""),
    ("en-GH", "USD", "US$", ""),
    ("en-GH", "EUR", "€", ""),
    ("en-GH", "MXN", "MX$", ""),
    ("en-GH", "COP", "COP\u{202F}", ""),
    ("en-GH", "ARS", "ARS\u{202F}", ""),
    ("en-GH", "PEN", "PEN\u{202F}", ""),
    ("en-GH", "CLP", "CLP\u{202F}", ""),
    ("en-IE", "USD", "US$", ""),
    ("en-IE", "EUR", "€", ""),
    ("en-IE", "MXN", "MX$", ""),
    ("en-IE", "COP", "COP\u{202F}", ""),
    ("en-IE", "ARS", "ARS\u{202F}", ""),
    ("en-IE", "PEN", "PEN\u{202F}", ""),
    ("en-IE", "CLP", "CLP\u{202F}", ""),
    ("en-IN", "USD", "$", ""),
    ("en-IN", "EUR", "€", ""),
    ("en-IN", "MXN", "MX$", ""),
    ("en-IN", "COP", "COP\u{202F}", ""),
    ("en-IN", "ARS", "ARS\u{202F}", ""),
    ("en-IN", "PEN", "PEN\u{202F}", ""),
    ("en-IN", "CLP", "CLP\u{202F}", ""),
    ("en-NG", "USD", "US$", ""),
    ("en-NG", "EUR", "€", ""),
    ("en-NG", "MXN", "MX$", ""),
    ("en-NG", "COP", "COP\u{202F}", ""),
    ("en-NG", "ARS", "ARS\u{202F}", ""),
    ("en-NG", "PEN", "PEN\u{202F}", ""),
    ("en-NG", "CLP", "CLP\u{202F}", ""),
    ("en-NZ", "USD", "US$", ""),
    ("en-NZ", "EUR", "€", ""),
    ("en-NZ", "MXN", "MX$", ""),
    ("en-NZ", "COP", "COP\u{202F}", ""),
    ("en-NZ", "ARS", "ARS\u{202F}", ""),
    ("en-NZ", "PEN", "PEN\u{202F}", ""),
    ("en-NZ", "CLP", "CLP\u{202F}", ""),
    ("en-PK", "USD", "US$", ""),
    ("en-PK", "EUR", "€", ""),
    ("en-PK", "MXN", "MX$", ""),
    ("en-PK", "COP", "COP\u{202F}", ""),
    ("en-PK", "ARS", "ARS\u{202F}", ""),
    ("en-PK", "PEN", "PEN\u{202F}", ""),
    ("en-PK", "CLP", "CLP\u{202F}", ""),
    ("en-SG", "USD", "US$", ""),
    ("en-SG", "EUR", "€", ""),
    ("en-SG", "MXN", "MX$", ""),
    ("en-SG", "COP", "COP\u{202F}", ""),
    ("en-SG", "ARS", "ARS\u{202F}", ""),
    ("en-SG", "PEN", "PEN\u{202F}", ""),
    ("en-SG", "CLP", "CLP\u{202F}", ""),
    ("en-US", "USD", "$", ""),
    ("en-US", "EUR", "€", ""),
    ("en-US", "MXN", "MX$", ""),
    ("en-US", "COP", "COP\u{202F}", ""),
    ("en-US", "ARS", "ARS\u{202F}", ""),
    ("en-US", "PEN", "PEN\u{202F}", ""),
    ("en-US", "CLP", "CLP\u{202F}", ""),
    ("es-419", "USD", "USD\u{202F}", ""),
    ("es-419", "EUR", "EUR\u{202F}", ""),
    ("es-419", "MXN", "MXN\u{202F}", ""),
    ("es-419", "COP", "COP\u{202F}", ""),
    ("es-419", "ARS", "ARS\u{202F}", ""),
    ("es-419", "PEN", "PEN\u{202F}", ""),
    ("es-419", "CLP", "CLP\u{202F}", ""),
    ("es-AR", "USD", "US$\u{202F}", ""),
    ("es-AR", "EUR", "EUR\u{202F}", ""),
    ("es-AR", "MXN", "MXN\u{202F}", ""),
    ("es-AR", "COP", "COP\u{202F}", ""),
    ("es-AR", "ARS", "$\u{202F}", ""),
    ("es-AR", "PEN", "PEN\u{202F}", ""),
    ("es-AR", "CLP", "CLP\u{202F}", ""),
    ("es-BO", "USD", "USD\u{202F}", ""),
    ("es-BO", "EUR", "EUR\u{202F}", ""),
    ("es-BO", "MXN", "MXN\u{202F}", ""),
    ("es-BO", "COP", "COP\u{202F}", ""),
    ("es-BO", "ARS", "ARS\u{202F}", ""),
    ("es-BO", "PEN", "PEN\u{202F}", ""),
    ("es-BO", "CLP", "CLP\u{202F}", ""),
    ("es-CL", "USD", "US$", ""),
    ("es-CL", "EUR", "EUR\u{202F}", ""),
    ("es-CL", "MXN", "MXN\u{202F}", ""),
    ("es-CL", "COP", "COP\u{202F}", ""),
    ("es-CL", "ARS", "ARS\u{202F}", ""),
    ("es-CL", "PEN", "PEN\u{202F}", ""),
    ("es-CL", "CLP", "$", ""),
    ("es-CO", "USD", "US$\u{202F}", ""),
    ("es-CO", "EUR", "EUR\u{202F}", ""),
    ("es-CO", "MXN", "MXN\u{202F}", ""),
    ("es-CO", "COP", "$\u{202F}", ""),
    ("es-CO", "ARS", "ARS\u{202F}", ""),
    ("es-CO", "PEN", "PEN\u{202F}", ""),
    ("es-CO", "CLP", "CLP\u{202F}", ""),
    ("es-DO", "USD", "US$", ""),
    ("es-DO", "EUR", "EUR\u{202F}", ""),
    ("es-DO", "MXN", "MXN\u{202F}", ""),
    ("es-DO", "COP", "COP\u{202F}", ""),
    ("es-DO", "ARS", "ARS\u{202F}", ""),
    ("es-DO", "PEN", "PEN\u{202F}", ""),
    ("es-DO", "CLP", "CLP\u{202F}", ""),
    ("es-ES", "USD", "", "\u{202F}US$"),
    ("es-ES", "EUR", "", "\u{202F}€"),
    ("es-ES", "MXN", "", "\u{202F}MXN"),
    ("es-ES", "COP", "", "\u{202F}COP"),
    ("es-ES", "ARS", "", "\u{202F}ARS"),
    ("es-ES", "PEN", "", "\u{202F}PEN"),
    ("es-ES", "CLP", "", "\u{202F}CLP"),
    ("es-GT", "USD", "USD\u{202F}", ""),
    ("es-GT", "EUR", "EUR\u{202F}", ""),
    ("es-GT", "MXN", "MXN\u{202F}", ""),
    ("es-GT", "COP", "COP\u{202F}", ""),
    ("es-GT", "ARS", "ARS\u{202F}", ""),
    ("es-GT", "PEN", "PEN\u{202F}", ""),
    ("es-GT", "CLP", "CLP\u{202F}", ""),
    ("es-HN", "USD", "USD\u{202F}", ""),
    ("es-HN", "EUR", "EUR\u{202F}", ""),
    ("es-HN", "MXN", "MXN\u{202F}", ""),
    ("es-HN", "COP", "COP\u{202F}", ""),
    ("es-HN", "ARS", "ARS\u{202F}", ""),
    ("es-HN", "PEN", "PEN\u{202F}", ""),
    ("es-HN", "CLP", "CLP\u{202F}", ""),
    ("es-MX", "USD", "USD\u{202F}", ""),
    ("es-MX", "EUR", "EUR\u{202F}", ""),
    ("es-MX", "MXN", "$", ""),
    ("es-MX", "COP", "COP\u{202F}", ""),
    ("es-MX", "ARS", "ARS\u{202F}", ""),
    ("es-MX", "PEN", "PEN\u{202F}", ""),
    ("es-MX", "CLP", "CLP\u{202F}", ""),
    ("es-PE", "USD", "USD\u{202F}", ""),
    ("es-PE", "EUR", "EUR\u{202F}", ""),
    ("es-PE", "MXN", "MXN\u{202F}", ""),
    ("es-PE", "COP", "COP\u{202F}", ""),
    ("es-PE", "ARS", "ARS\u{202F}", ""),
    ("es-PE", "PEN", "S/\u{202F}", ""),
    ("es-PE", "CLP", "CLP\u{202F}", ""),
    ("es-PY", "USD", "USD\u{202F}", ""),
    ("es-PY", "EUR", "EUR\u{202F}", ""),
    ("es-PY", "MXN", "MXN\u{202F}", ""),
    ("es-PY", "COP", "COP\u{202F}", ""),
    ("es-PY", "ARS", "ARS\u{202F}", ""),
    ("es-PY", "PEN", "PEN\u{202F}", ""),
    ("es-PY", "CLP", "CLP\u{202F}", ""),
    ("es-UY", "USD", "US$\u{202F}", ""),
    ("es-UY", "EUR", "EUR\u{202F}", ""),
    ("es-UY", "MXN", "MXN\u{202F}", ""),
    ("es-UY", "COP", "COP\u{202F}", ""),
    ("es-UY", "ARS", "ARS\u{202F}", ""),
    ("es-UY", "PEN", "PEN\u{202F}", ""),
    ("es-UY", "CLP", "CLP\u{202F}", ""),
    ("es-VE", "USD", "USD\u{202F}", ""),
    ("es-VE", "EUR", "EUR\u{202F}", ""),
    ("es-VE", "MXN", "MXN\u{202F}", ""),
    ("es-VE", "COP", "COP\u{202F}", ""),
    ("es-VE", "ARS", "ARS\u{202F}", ""),
    ("es-VE", "PEN", "PEN\u{202F}", ""),
    ("es-VE", "CLP", "CLP\u{202F}", ""),
    ("fr-CA", "USD", "", "\u{202F}$\u{202F}US"),
    ("fr-CA", "EUR", "", "\u{202F}€"),
    ("fr-CA", "MXN", "", "\u{202F}MXN"),
    ("fr-CA", "COP", "", "\u{202F}COP"),
    ("fr-CA", "ARS", "", "\u{202F}ARS"),
    ("fr-CA", "PEN", "", "\u{202F}PEN"),
    ("fr-CA", "CLP", "", "\u{202F}CLP"),
    ("fr-FR", "USD", "", "\u{202F}$US"),
    ("fr-FR", "EUR", "", "\u{202F}€"),
    ("fr-FR", "MXN", "", "\u{202F}$MX"),
    ("fr-FR", "COP", "", "\u{202F}$CO"),
    ("fr-FR", "ARS", "", "\u{202F}$AR"),
    ("fr-FR", "PEN", "", "\u{202F}PEN"),
    ("fr-FR", "CLP", "", "\u{202F}$CL"),
    ("it-IT", "USD", "", "\u{202F}USD"),
    ("it-IT", "EUR", "", "\u{202F}€"),
    ("it-IT", "MXN", "", "\u{202F}MXN"),
    ("it-IT", "COP", "", "\u{202F}COP"),
    ("it-IT", "ARS", "", "\u{202F}ARS"),
    ("it-IT", "PEN", "", "\u{202F}PEN"),
    ("it-IT", "CLP", "", "\u{202F}CLP"),
    ("ja-JP", "USD", "$", ""),
    ("ja-JP", "EUR", "€", ""),
    ("ja-JP", "MXN", "MX$", ""),
    ("ja-JP", "COP", "COP\u{202F}", ""),
    ("ja-JP", "ARS", "ARS\u{202F}", ""),
    ("ja-JP", "PEN", "PEN\u{202F}", ""),
    ("ja-JP", "CLP", "CLP\u{202F}", ""),
    ("nl-NL", "USD", "US$\u{202F}", ""),
    ("nl-NL", "EUR", "€\u{202F}", ""),
    ("nl-NL", "MXN", "MX$\u{202F}", ""),
    ("nl-NL", "COP", "COP\u{202F}", ""),
    ("nl-NL", "ARS", "ARS\u{202F}", ""),
    ("nl-NL", "PEN", "PEN\u{202F}", ""),
    ("nl-NL", "CLP", "CLP\u{202F}", ""),
    ("pt-BR", "USD", "US$\u{202F}", ""),
    ("pt-BR", "EUR", "€\u{202F}", ""),
    ("pt-BR", "MXN", "MX$\u{202F}", ""),
    ("pt-BR", "COP", "COP\u{202F}", ""),
    ("pt-BR", "ARS", "ARS\u{202F}", ""),
    ("pt-BR", "PEN", "PEN\u{202F}", ""),
    ("pt-BR", "CLP", "CLP\u{202F}", ""),
    ("pt-PT", "USD", "", "\u{202F}US$"),
    ("pt-PT", "EUR", "", "\u{202F}€"),
    ("pt-PT", "MXN", "", "\u{202F}MX$"),
    ("pt-PT", "COP", "", "\u{202F}COP"),
    ("pt-PT", "ARS", "", "\u{202F}ARS"),
    ("pt-PT", "PEN", "", "\u{202F}PEN"),
    ("pt-PT", "CLP", "", "\u{202F}CLP"),
    ("sr-RS", "USD", "", "\u{202F}US$"),
    ("sr-RS", "EUR", "", "\u{202F}€"),
    ("sr-RS", "MXN", "", "\u{202F}MX$"),
    ("sr-RS", "COP", "", "\u{202F}COP"),
    ("sr-RS", "ARS", "", "\u{202F}ARS"),
    ("sr-RS", "PEN", "", "\u{202F}PEN"),
    ("sr-RS", "CLP", "", "\u{202F}CLP"),
    ("sv-SE", "USD", "", "\u{202F}US$"),
    ("sv-SE", "EUR", "", "\u{202F}€"),
    ("sv-SE", "MXN", "", "\u{202F}MX$"),
    ("sv-SE", "COP", "", "\u{202F}COP"),
    ("sv-SE", "ARS", "", "\u{202F}ARS"),
    ("sv-SE", "PEN", "", "\u{202F}PEN"),
    ("sv-SE", "CLP", "", "\u{202F}CLP"),
    ("th-TH", "USD", "US$", ""),
    ("th-TH", "EUR", "€", ""),
    ("th-TH", "MXN", "MX$", ""),
    ("th-TH", "COP", "COP\u{202F}", ""),
    ("th-TH", "ARS", "ARS\u{202F}", ""),
    ("th-TH", "PEN", "PEN\u{202F}", ""),
    ("th-TH", "CLP", "CLP\u{202F}", ""),
    ("zh-CN", "USD", "US$", ""),
    ("zh-CN", "EUR", "€", ""),
    ("zh-CN", "MXN", "MX$", ""),
    ("zh-CN", "COP", "COP\u{202F}", ""),
    ("zh-CN", "ARS", "ARS\u{202F}", ""),
    ("zh-CN", "PEN", "PEN\u{202F}", ""),
    ("zh-CN", "CLP", "CLP\u{202F}", ""),
    ("zh-HK", "USD", "US$", ""),
    ("zh-HK", "EUR", "€", ""),
    ("zh-HK", "MXN", "MX$", ""),
    ("zh-HK", "COP", "COP\u{202F}", ""),
    ("zh-HK", "ARS", "ARS\u{202F}", ""),
    ("zh-HK", "PEN", "PEN\u{202F}", ""),
    ("zh-HK", "CLP", "CLP\u{202F}", ""),
];
