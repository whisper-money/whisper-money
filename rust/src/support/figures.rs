//! Numbers and amounts as ICU writes them in a locale: `Money::formatIn()` and `App\Support\Figures`,
//! for the monthly summary's sentences and the shareable cards alike.
//!
//! Rust has no ICU, so the separators, group sizes, digits and currency affixes of every locale the
//! app formats in come from `number_formats.json`, which `scripts/number-formats.php` reads off the
//! PHP app's own formatter. Rounding follows ICU's: half to even, on the shortest decimal that
//! reads back as the same float.

use crate::locale::Translations;
use std::collections::HashMap;
use std::sync::OnceLock;

use serde::Deserialize;

use crate::currencies;
use crate::support::money;

#[derive(Deserialize)]
struct Table {
    locales: HashMap<String, Locale>,
}

#[derive(Deserialize)]
struct Locale {
    number: NumberSymbols,
    money: MoneySymbols,
}

/// How the digits of one style are laid out.
#[derive(Deserialize)]
struct Layout {
    group: String,
    decimal: String,
    primary: usize,
    secondary: usize,
    zero: char,
    groups_four_digits: bool,
}

#[derive(Deserialize)]
struct NumberSymbols {
    #[serde(flatten)]
    layout: Layout,
    minus: String,
}

#[derive(Deserialize)]
struct MoneySymbols {
    #[serde(flatten)]
    layout: Layout,
    /// Per currency: the positive prefix and suffix, then the negative ones.
    affixes: HashMap<String, [String; 4]>,
}

fn table() -> &'static Table {
    static TABLE: OnceLock<Table> = OnceLock::new();

    TABLE.get_or_init(|| {
        serde_json::from_str(include_str!("number_formats.json")).expect("number_formats.json is valid")
    })
}

/// An amount in minor units as the locale writes it in its currency: `Money::formatIn()`, with
/// `decimals` overriding the currency's own scale. An unknown locale or currency falls back to
/// [`money::format`], as PHP does when ICU refuses.
#[must_use]
pub fn money_in(amount: i64, currency: &str, locale: &str, decimals: Option<u8>) -> String {
    let currency_code = currency.to_ascii_uppercase();
    let Some((symbols, affixes)) = table()
        .locales
        .get(locale)
        .and_then(|entry| Some((&entry.money, entry.money.affixes.get(&currency_code)?)))
    else {
        return money::format(amount, currency);
    };
    let decimals = decimals.unwrap_or_else(|| currencies::decimals_of(currency));
    let (negative, body) = digits(money::to_major(amount, currency), decimals, &symbols.layout);
    let [prefix, suffix, negative_prefix, negative_suffix] = affixes;

    if negative {
        format!("{negative_prefix}{body}{negative_suffix}")
    } else {
        format!("{prefix}{body}{suffix}")
    }
}

/// A plain number with exactly `decimals` decimals, as the locale writes it.
#[must_use]
pub fn number(value: f64, locale: &str, decimals: u8) -> String {
    let Some(entry) = table().locales.get(locale) else {
        return money::number_format(value, decimals);
    };
    let symbols = &entry.number;
    let (negative, body) = digits(value, decimals, &symbols.layout);

    if negative {
        format!("{}{body}", symbols.minus)
    } else {
        body
    }
}

/// A percentage as the reader's locale writes it, `+` in front when `signed`: `Figures::percent()`.
/// Spanish and French put a narrow space before the sign.
#[must_use]
pub fn percent(value: f64, locale: &str, signed: bool, decimals: u8) -> String {
    let written = number(value, locale, decimals);
    let sign = if signed && written.starts_with(char::is_numeric) {
        "+"
    } else {
        ""
    };
    let separator = if matches!(locale.get(..2), Some("es" | "fr")) {
        "\u{202F}"
    } else {
        ""
    };

    format!("{sign}{written}{separator}%")
}

/// A whole number with the locale's thousands separator: `Figures::count()`.
#[must_use]
#[allow(clippy::cast_precision_loss, reason = "counts fit an f64")]
pub fn count(value: i64, locale: &str) -> String {
    number(value as f64, locale, 0)
}

/// A line for each count that isn't zero, the number written as the language writes it:
/// `trans_choice()` of each key.
#[must_use]
pub fn counted<const N: usize>(counts: [(&str, u64); N], lines: &Translations, language: &str) -> Vec<String> {
    counts
        .into_iter()
        .filter(|(_, count)| *count > 0)
        .map(|(key, count)| {
            let count = i64::try_from(count).unwrap_or(i64::MAX);
            lines.choice(key, count, &[("count", &self::count(count, language))])
        })
        .collect()
}

/// Whether the value is negative, and its digits laid out. ICU keeps the sign of a negative value
/// that rounds to zero (`-0.0%`).
fn digits(value: f64, decimals: u8, layout: &Layout) -> (bool, String) {
    let (integer, fraction) = round_half_even(value.abs(), usize::from(decimals));
    let negative = value < 0.0;

    let mut body = group(&integer, layout);
    if !fraction.is_empty() {
        body.push_str(&layout.decimal);
        body.push_str(&fraction);
    }
    let offset = u32::from(layout.zero) - u32::from('0');
    let body = body
        .chars()
        .map(|character| match character {
            '0'..='9' => char::from_u32(u32::from(character) + offset).unwrap_or(character),
            other => other,
        })
        .collect();

    (negative, body)
}

fn group(integer: &str, layout: &Layout) -> String {
    if integer.len() <= layout.primary || (integer.len() == 4 && !layout.groups_four_digits) {
        return integer.to_owned();
    }

    let (head, tail) = integer.split_at(integer.len() - layout.primary);
    let mut groups = vec![tail];
    let mut rest = head;
    while rest.len() > layout.secondary {
        let (left, right) = rest.split_at(rest.len() - layout.secondary);
        groups.push(right);
        rest = left;
    }
    groups.push(rest);
    groups.reverse();

    groups.join(&layout.group)
}

/// The integer and fraction digits of `value` rounded half to even at `decimals`, taken from the
/// shortest decimal that reads back as the same float, as ICU rounds a double.
fn round_half_even(value: f64, decimals: usize) -> (String, String) {
    let shortest = format!("{value}");
    let (integer, fraction) = shortest.split_once('.').unwrap_or((&shortest, ""));
    let mut digits: Vec<u8> = integer
        .bytes()
        .chain(fraction.bytes().chain(std::iter::repeat(b'0')).take(decimals))
        .collect();
    let rest = fraction.get(decimals..).unwrap_or("");

    let round_up = match rest.bytes().next() {
        Some(b'6'..=b'9') => true,
        Some(b'5') => {
            rest.bytes().skip(1).any(|digit| digit != b'0') || digits.last().is_some_and(|last| (last - b'0') % 2 == 1)
        }
        _ => false,
    };
    if round_up {
        let mut index = digits.len();
        loop {
            if index == 0 {
                digits.insert(0, b'1');
                break;
            }
            index -= 1;
            if digits[index] == b'9' {
                digits[index] = b'0';
            } else {
                digits[index] += 1;
                break;
            }
        }
    }

    let split = digits.len() - decimals;
    let integer = String::from_utf8_lossy(&digits[..split])
        .trim_start_matches('0')
        .to_owned();
    let integer = if integer.is_empty() { "0".to_owned() } else { integer };

    (integer, String::from_utf8_lossy(&digits[split..]).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::locale::FORMAT_LOCALES;

    /// A region missing from the table would fall back to the plain format without a word.
    #[test]
    fn an_amount_can_be_written_in_every_region_offered() {
        let unique: std::collections::HashSet<_> = FORMAT_LOCALES.iter().collect();
        assert!(!unique.is_empty());
        assert_eq!(unique.len(), FORMAT_LOCALES.len());

        for region in FORMAT_LOCALES {
            let entry = table().locales.get(*region).unwrap_or_else(|| panic!("{region}"));

            assert!(entry.money.affixes.contains_key("EUR"), "{region}");
        }
    }

    #[test]
    fn amounts_read_as_each_region_writes_them() {
        assert_eq!(money_in(123_456, "EUR", "en-US", None), "€1,234.56");
        assert_eq!(money_in(123_456, "EUR", "es-ES", None), "1.234,56\u{202F}€");
        assert_eq!(money_in(-123_456, "USD", "es-ES", None), "-1.234,56\u{202F}US$");
        assert_eq!(money_in(12_345_678, "INR", "en-IN", None), "₹1,23,456.78");
        assert_eq!(money_in(500_000, "EUR", "es-ES", Some(0)), "5.000\u{202F}€");
        assert_eq!(money_in(1_500, "JPY", "en-US", None), "¥1,500");
    }

    #[test]
    fn percentages_round_half_to_even_on_the_shortest_decimal() {
        assert_eq!(percent(35.5, "en", false, 1), "35.5%");
        assert_eq!(percent(35.5, "es", false, 1), "35,5\u{202F}%");
        assert_eq!(percent(12.25, "en", false, 1), "12.2%");
        assert_eq!(percent(2.675, "en", false, 2), "2.68%");
        assert_eq!(percent(18.4, "es", true, 1), "+18,4\u{202F}%");
        assert_eq!(percent(-3.0, "en", false, 0), "-3%");
        assert_eq!(percent(12.5, "es-ES", false, 1), "12,5\u{202F}%");
        assert_eq!(percent(12.5, "en-US", true, 0), "+12%");
        assert_eq!(percent(-0.04, "en", false, 1), "-0.0%");
        assert_eq!(percent(-0.04, "es", false, 1), "-0,0\u{202F}%");
        assert_eq!(percent(-0.4, "en", true, 0), "-0%");
        assert_eq!(money_in(-1, "EUR", "en-US", Some(0)), "-€0");
        assert_eq!(percent(99.96, "en", false, 1), "100.0%");
    }

    #[test]
    fn counts_carry_the_thousands_separator() {
        assert_eq!(count(1_234_567, "en"), "1,234,567");
        assert_eq!(count(12, "fr"), "12");
    }
}
