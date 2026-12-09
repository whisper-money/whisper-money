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

/// The currencies a user may keep their totals in.
pub fn primary_options(translations: &Translations) -> Vec<CurrencyOption> {
    options(translations, |currency| currency.allows_primary)
}

/// The currencies an account may hold.
pub fn account_options(translations: &Translations) -> Vec<CurrencyOption> {
    options(translations, |currency| currency.allows_account)
}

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
    fn every_offered_currency_has_a_scale() {
        assert_eq!(decimals().len(), CURRENCIES.len());
    }
}
