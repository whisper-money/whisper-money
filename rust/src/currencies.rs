//! The currencies the app holds money in: the PHP app's `config/currencies.php` options and
//! `App\Services\CurrencyOptions`.

use serde::Serialize;
use serde_json::{Map, Value};

use crate::locale::Translations;

pub struct Currency {
    pub code: &'static str,
    /// The English name, which is the translation key.
    pub name: &'static str,
    pub allows_primary: bool,
    pub allows_account: bool,
    /// Minor units per major unit, as a power of ten.
    pub decimals: u8,
}

/// A currency as a picker lists it, its name translated.
#[derive(Serialize)]
pub struct CurrencyOption {
    pub code: &'static str,
    pub name: String,
}

// @parity config:currencies.options
pub const CURRENCIES: &[Currency] = &[
    Currency {
        code: "USD",
        name: "US Dollar",
        allows_primary: true,
        allows_account: true,
        decimals: 2,
    },
    Currency {
        code: "EUR",
        name: "Euro",
        allows_primary: true,
        allows_account: true,
        decimals: 2,
    },
    Currency {
        code: "GBP",
        name: "British Pound",
        allows_primary: true,
        allows_account: true,
        decimals: 2,
    },
    Currency {
        code: "JPY",
        name: "Japanese Yen",
        allows_primary: true,
        allows_account: true,
        decimals: 0,
    },
    Currency {
        code: "CHF",
        name: "Swiss Franc",
        allows_primary: true,
        allows_account: true,
        decimals: 2,
    },
    Currency {
        code: "CZK",
        name: "Czech Koruna",
        allows_primary: true,
        allows_account: true,
        decimals: 2,
    },
    Currency {
        code: "CAD",
        name: "Canadian Dollar",
        allows_primary: true,
        allows_account: true,
        decimals: 2,
    },
    Currency {
        code: "AUD",
        name: "Australian Dollar",
        allows_primary: true,
        allows_account: true,
        decimals: 2,
    },
    Currency {
        code: "NZD",
        name: "New Zealand Dollar",
        allows_primary: true,
        allows_account: true,
        decimals: 2,
    },
    Currency {
        code: "CNY",
        name: "Chinese Yuan",
        allows_primary: true,
        allows_account: true,
        decimals: 2,
    },
    Currency {
        code: "INR",
        name: "Indian Rupee",
        allows_primary: true,
        allows_account: true,
        decimals: 2,
    },
    Currency {
        code: "PKR",
        name: "Pakistani Rupee",
        allows_primary: true,
        allows_account: true,
        decimals: 0,
    },
    Currency {
        code: "MXN",
        name: "Mexican Peso",
        allows_primary: true,
        allows_account: true,
        decimals: 2,
    },
    Currency {
        code: "ARS",
        name: "Argentine Peso",
        allows_primary: true,
        allows_account: true,
        decimals: 2,
    },
    Currency {
        code: "BOB",
        name: "Bolivian Boliviano",
        allows_primary: true,
        allows_account: true,
        decimals: 2,
    },
    Currency {
        code: "CLP",
        name: "Chilean Peso",
        allows_primary: true,
        allows_account: true,
        decimals: 0,
    },
    Currency {
        code: "PYG",
        name: "Paraguayan Guarani",
        allows_primary: true,
        allows_account: true,
        decimals: 0,
    },
    Currency {
        code: "PEN",
        name: "Peruvian Sol",
        allows_primary: true,
        allows_account: true,
        decimals: 2,
    },
    Currency {
        code: "UYU",
        name: "Uruguayan Peso",
        allows_primary: true,
        allows_account: true,
        decimals: 2,
    },
    Currency {
        code: "VES",
        name: "Venezuelan Bolívar",
        allows_primary: true,
        allows_account: true,
        decimals: 2,
    },
    Currency {
        code: "BRL",
        name: "Brazilian Real",
        allows_primary: true,
        allows_account: true,
        decimals: 2,
    },
    Currency {
        code: "COP",
        name: "Colombian Peso",
        allows_primary: true,
        allows_account: true,
        decimals: 0,
    },
    Currency {
        code: "DOP",
        name: "Dominican Peso",
        allows_primary: true,
        allows_account: true,
        decimals: 2,
    },
    Currency {
        code: "SAR",
        name: "Saudi Riyal",
        allows_primary: true,
        allows_account: true,
        decimals: 2,
    },
    Currency {
        code: "KWD",
        name: "Kuwaiti Dinar",
        allows_primary: true,
        allows_account: true,
        decimals: 3,
    },
    Currency {
        code: "BTC",
        name: "Bitcoin",
        allows_primary: false,
        allows_account: true,
        decimals: 8,
    },
    Currency {
        code: "RSD",
        name: "Serbian Dinar",
        allows_primary: true,
        allows_account: true,
        decimals: 2,
    },
    Currency {
        code: "NGN",
        name: "Nigerian Naira",
        allows_primary: true,
        allows_account: true,
        decimals: 2,
    },
    Currency {
        code: "GHS",
        name: "Ghanaian Cedi",
        allows_primary: true,
        allows_account: true,
        decimals: 2,
    },
    Currency {
        code: "SEK",
        name: "Swedish Krona",
        allows_primary: true,
        allows_account: true,
        decimals: 2,
    },
    Currency {
        code: "GTQ",
        name: "Guatemalan Quetzal",
        allows_primary: true,
        allows_account: true,
        decimals: 2,
    },
    Currency {
        code: "HNL",
        name: "Honduran Lempira",
        allows_primary: true,
        allows_account: true,
        decimals: 2,
    },
    Currency {
        code: "HKD",
        name: "Hong Kong Dollar",
        allows_primary: true,
        allows_account: true,
        decimals: 2,
    },
    Currency {
        code: "THB",
        name: "Thai Baht",
        allows_primary: true,
        allows_account: true,
        decimals: 2,
    },
    Currency {
        code: "DKK",
        name: "Danish Krone",
        allows_primary: true,
        allows_account: true,
        decimals: 2,
    },
    Currency {
        code: "SGD",
        name: "Singapore Dollar",
        allows_primary: true,
        allows_account: true,
        decimals: 2,
    },
];

/// The currency each two-letter region keeps its money in: `config/currencies.php`'s `by_region`.
// @parity config:currencies.by_region
const BY_REGION: &[(&str, &str)] = &[
    ("AD", "EUR"),
    ("AR", "ARS"),
    ("AT", "EUR"),
    ("AU", "AUD"),
    ("BE", "EUR"),
    ("BG", "EUR"),
    ("BO", "BOB"),
    ("BR", "BRL"),
    ("CA", "CAD"),
    ("CH", "CHF"),
    ("CL", "CLP"),
    ("CN", "CNY"),
    ("CO", "COP"),
    ("CY", "EUR"),
    ("CZ", "CZK"),
    ("DE", "EUR"),
    ("DK", "DKK"),
    ("DO", "DOP"),
    ("EE", "EUR"),
    ("ES", "EUR"),
    ("FI", "EUR"),
    ("FR", "EUR"),
    ("GB", "GBP"),
    ("GH", "GHS"),
    ("GR", "EUR"),
    ("GT", "GTQ"),
    ("HK", "HKD"),
    ("HN", "HNL"),
    ("HR", "EUR"),
    ("IE", "EUR"),
    ("IN", "INR"),
    ("IT", "EUR"),
    ("JP", "JPY"),
    ("KW", "KWD"),
    ("LI", "CHF"),
    ("LT", "EUR"),
    ("LU", "EUR"),
    ("LV", "EUR"),
    ("MC", "EUR"),
    ("ME", "EUR"),
    ("MT", "EUR"),
    ("MX", "MXN"),
    ("NG", "NGN"),
    ("NL", "EUR"),
    ("NZ", "NZD"),
    ("PE", "PEN"),
    ("PK", "PKR"),
    ("PT", "EUR"),
    ("PY", "PYG"),
    ("RS", "RSD"),
    ("SA", "SAR"),
    ("SE", "SEK"),
    ("SG", "SGD"),
    ("SI", "EUR"),
    ("SK", "EUR"),
    ("SM", "EUR"),
    ("TH", "THB"),
    ("US", "USD"),
    ("UY", "UYU"),
    ("VA", "EUR"),
    ("VE", "VES"),
    ("XK", "EUR"),
];

/// The currency `by_region` maps a two-letter region to: `CurrencyOptions::forRegion()`.
pub fn for_region(region: &str) -> Option<&'static str> {
    BY_REGION
        .iter()
        .find(|(code, _)| code.eq_ignore_ascii_case(region))
        .map(|(_, currency)| *currency)
}

/// The currency of the country a timezone sits in, or `None` for a zone with no country or one we
/// map no currency for: `CurrencyOptions::forTimezone()`.
pub fn for_timezone(timezone: Option<&str>) -> Option<&'static str> {
    for_region(crate::support::timezone::country_of(timezone?)?)
}

/// The currency of a format locale's region, or the dollar: `CurrencyOptions::forFormatLocale()`.
pub fn for_format_locale(format_locale: &str) -> &'static str {
    let region = format_locale
        .get(format_locale.len().saturating_sub(2)..)
        .unwrap_or_default();

    for_region(region).unwrap_or("USD")
}

/// The currencies a user may keep their totals in.
pub fn primary_options(translations: &Translations) -> Vec<CurrencyOption> {
    options(translations, |currency| currency.allows_primary)
}

/// The currencies an account may hold.
pub fn account_options(translations: &Translations) -> Vec<CurrencyOption> {
    options(translations, |currency| currency.allows_account)
}

/// The codes of the currencies a user may keep their totals in.
pub fn primary_codes() -> impl Iterator<Item = &'static str> {
    CURRENCIES
        .iter()
        .filter(|currency| currency.allows_primary)
        .map(|currency| currency.code)
}

/// The codes of the currencies an account may hold.
pub fn account_codes() -> impl Iterator<Item = &'static str> {
    CURRENCIES
        .iter()
        .filter(|currency| currency.allows_account)
        .map(|currency| currency.code)
}

/// A currency's minor units per major unit, as a power of ten: 2 for one the app doesn't list
/// (`CurrencyOptions::decimals`).
#[must_use]
pub fn decimals_of(code: &str) -> u8 {
    CURRENCIES
        .iter()
        .find(|currency| currency.code.eq_ignore_ascii_case(code))
        .map_or(DEFAULT_DECIMALS, |currency| currency.decimals)
}

/// The scale of a code the list doesn't know: the 2 every row stored before per-currency scales uses.
pub const DEFAULT_DECIMALS: u8 = 2;

/// Every currency's decimals, keyed by code.
pub fn decimals() -> Map<String, Value> {
    CURRENCIES
        .iter()
        .map(|currency| (currency.code.to_owned(), Value::from(currency.decimals)))
        .collect()
}

fn options(translations: &Translations, offered: impl Fn(&Currency) -> bool) -> Vec<CurrencyOption> {
    CURRENCIES
        .iter()
        .filter(|currency| offered(currency))
        .map(|currency| CurrencyOption {
            code: currency.code,
            name: translations.get(currency.name),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_regions_are_the_php_configs() {
        let path = format!("{}/../config/currencies.php", env!("CARGO_MANIFEST_DIR"));
        let config = std::fs::read_to_string(&path).unwrap();
        let by_region = &config[config.find("'by_region'").unwrap()..];
        let by_region = &by_region[..by_region.find("],").unwrap()];
        let php: Vec<String> = by_region
            .lines()
            .filter_map(|line| line.trim().strip_suffix(','))
            .filter(|line| line.contains("=>"))
            .map(str::to_owned)
            .collect();
        let rust: Vec<String> = BY_REGION
            .iter()
            .map(|(region, currency)| format!("'{region}' => '{currency}'"))
            .collect();

        assert_eq!(rust, php);
    }

    #[test]
    fn a_currency_is_read_off_a_region_or_a_timezone() {
        assert_eq!(for_region("es"), Some("EUR"));
        assert_eq!(for_timezone(Some("Asia/Karachi")), Some("PKR"));
        assert_eq!(for_timezone(Some("UTC")), None);
        assert_eq!(for_format_locale("es-419"), "USD");
        assert_eq!(for_format_locale("en-GB"), "GBP");
    }

    /// The scale of every currency that isn't on the default, spelled out: money is stored at
    /// these scales, so moving one is a data migration, not an edit to the list.
    const EXPECTED_DECIMALS: &[(&str, u8)] = &[
        ("COP", 0),
        ("CLP", 0),
        ("PYG", 0),
        ("JPY", 0),
        ("PKR", 0),
        ("KWD", 3),
        ("BTC", 8),
    ];

    fn expected(code: &str) -> u8 {
        EXPECTED_DECIMALS
            .iter()
            .find(|(expected, _)| *expected == code)
            .map_or(2, |(_, decimals)| *decimals)
    }

    #[test]
    fn every_currency_keeps_its_documented_scale() {
        for (code, decimals) in decimals() {
            assert_eq!(decimals, Value::from(expected(&code)), "{code} changed scale");
        }
    }

    #[test]
    fn no_documented_scale_names_a_currency_the_app_no_longer_offers() {
        let offered = decimals();

        for (code, _) in EXPECTED_DECIMALS {
            assert!(offered.contains_key(*code), "{code} is no longer offered");
        }
    }

    #[test]
    fn an_unknown_currency_keeps_two_decimals() {
        assert_eq!(decimals_of("XXX"), 2);
        assert_eq!(decimals_of("kwd"), 3);
    }

    #[test]
    fn a_timezone_resolves_to_the_currency_of_its_country() {
        for (timezone, currency) in [
            (Some("Asia/Kolkata"), Some("INR")),
            (Some("Atlantic/Canary"), Some("EUR")),
            (Some("Europe/Vaduz"), Some("CHF")),
            (Some("America/Argentina/Buenos_Aires"), Some("ARS")),
            (Some("UTC"), None),
            (Some("Asia/Calcutta"), Some("INR")),
            (Some("Asia/Dhaka"), None),
            (Some("Not/AZone"), None),
            (Some(""), None),
            (None, None),
        ] {
            assert_eq!(for_timezone(timezone), currency, "{timezone:?}");
        }
    }

    #[test]
    fn every_offered_currency_has_a_scale() {
        assert_eq!(decimals().len(), CURRENCIES.len());
    }
}
