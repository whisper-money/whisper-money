//! What the app charges: the PHP app's `config/subscriptions.php` plans, `App\Support\PriceTiers`
//! and `App\Support\PricingRegion`, as the pricing screens are handed them.

use serde_json::{Value, json};

use crate::config::subscriptions::Subscriptions;

/// The plan keys, in the order the pricing screens list them.
// @parity config:subscriptions.plans
pub const PLANS: &[&str] = &[MONTHLY, YEARLY];

pub const MONTHLY: &str = "monthly";
pub const YEARLY: &str = "yearly";

/// `subscriptions.retention_coupon`: what the coupon `stripe:ensure-launch-coupons` creates takes off,
/// and for how many months.
// @parity config:subscriptions.retention_coupon.percent_off
pub const RETENTION_PERCENT_OFF: i32 = 30;
// @parity config:subscriptions.retention_coupon.duration_in_months
pub const RETENTION_MONTHS: i32 = 3;

/// `subscriptions.second_offer_coupon`: the same of the second offer's coupon.
// @parity config:subscriptions.second_offer_coupon.percent_off
pub const SECOND_OFFER_PERCENT_OFF: i32 = 30;
// @parity config:subscriptions.second_offer_coupon.duration_in_months
pub const SECOND_OFFER_MONTHS: i32 = 3;

/// The default price tier, which every plan is quoted at unless the user was placed in another.
pub const DEFAULT_TIER: &str = "high";

/// The regional price, offered to users detected in Latin America while it is on.
pub const LATAM_TIER: &str = "latam";

/// The price before the current one. Never offered: it is only here so the subscriptions still
/// paying it are recognised, and apart from latam's since those keep their bank connections.
const LOW_TIER: &str = "low";

/// Every tier a subscription may be paying: `PriceTiers::names()`.
const TIERS: [&str; 3] = [DEFAULT_TIER, LOW_TIER, LATAM_TIER];

/// The plan feature line the latam price doesn't include.
const BANK_CONNECTION_FEATURE: &str = "Connect bank accounts";

const FEATURES: &[&str] = &[
    BANK_CONNECTION_FEATURE,
    "AI Suggestions",
    "Custom dashboards with AI-built widgets",
    "Unlimited accounts",
    "Unlimited transactions",
    "Your data stays yours",
    "Smart categorization",
    "Smart recurring charge detection",
    "Automation rules",
    "Visual insights & reports",
    "Priority support",
];

/// The `America/*` timezones of the Latin American countries, which place an anonymous visitor
/// in the latam price: `PricingRegion::latamTimezones()` as PHP's timezone database lists them.
const LATAM_TIMEZONES: &[&str] = &[
    "America/Anguilla",
    "America/Antigua",
    "America/Araguaina",
    "America/Argentina/Buenos_Aires",
    "America/Argentina/Catamarca",
    "America/Argentina/ComodRivadavia",
    "America/Argentina/Cordoba",
    "America/Argentina/Jujuy",
    "America/Argentina/La_Rioja",
    "America/Argentina/Mendoza",
    "America/Argentina/Rio_Gallegos",
    "America/Argentina/Salta",
    "America/Argentina/San_Juan",
    "America/Argentina/San_Luis",
    "America/Argentina/Tucuman",
    "America/Argentina/Ushuaia",
    "America/Aruba",
    "America/Asuncion",
    "America/Bahia",
    "America/Bahia_Banderas",
    "America/Barbados",
    "America/Belem",
    "America/Belize",
    "America/Boa_Vista",
    "America/Bogota",
    "America/Buenos_Aires",
    "America/Campo_Grande",
    "America/Cancun",
    "America/Caracas",
    "America/Catamarca",
    "America/Cayenne",
    "America/Cayman",
    "America/Chihuahua",
    "America/Ciudad_Juarez",
    "America/Cordoba",
    "America/Costa_Rica",
    "America/Coyhaique",
    "America/Cuiaba",
    "America/Curacao",
    "America/Dominica",
    "America/Eirunepe",
    "America/El_Salvador",
    "America/Ensenada",
    "America/Fortaleza",
    "America/Grand_Turk",
    "America/Grenada",
    "America/Guadeloupe",
    "America/Guatemala",
    "America/Guayaquil",
    "America/Guyana",
    "America/Havana",
    "America/Hermosillo",
    "America/Jamaica",
    "America/Jujuy",
    "America/Kralendijk",
    "America/La_Paz",
    "America/Lima",
    "America/Lower_Princes",
    "America/Maceio",
    "America/Managua",
    "America/Manaus",
    "America/Marigot",
    "America/Martinique",
    "America/Matamoros",
    "America/Mazatlan",
    "America/Mendoza",
    "America/Merida",
    "America/Mexico_City",
    "America/Monterrey",
    "America/Montevideo",
    "America/Montserrat",
    "America/Nassau",
    "America/Noronha",
    "America/Ojinaga",
    "America/Panama",
    "America/Paramaribo",
    "America/Port-au-Prince",
    "America/Port_of_Spain",
    "America/Porto_Acre",
    "America/Porto_Velho",
    "America/Puerto_Rico",
    "America/Punta_Arenas",
    "America/Recife",
    "America/Rio_Branco",
    "America/Rosario",
    "America/Santa_Isabel",
    "America/Santarem",
    "America/Santiago",
    "America/Santo_Domingo",
    "America/Sao_Paulo",
    "America/St_Barthelemy",
    "America/St_Kitts",
    "America/St_Lucia",
    "America/St_Thomas",
    "America/St_Vincent",
    "America/Tegucigalpa",
    "America/Tijuana",
    "America/Tortola",
    "America/Virgin",
];

/// A plan's price at one tier: the price shown, the one struck through, and the Stripe price
/// that charges it.
struct TierPrice {
    price: f64,
    original_price: Option<f64>,
    stripe_lookup_key: &'static str,
}

/// The configured plans quoted at `tier`: `PriceTiers::configuredPlansFor()`.
pub fn plans(tier: &str) -> Value {
    let plans: serde_json::Map<String, Value> = PLANS
        .iter()
        .map(|plan| ((*plan).to_owned(), plan_at(plan, tier)))
        .collect();

    Value::Object(plans)
}

/// The latam plans, without the feature line their price doesn't include.
pub fn latam_plans() -> Value {
    let mut plans = plans(LATAM_TIER);

    for plan in plans.as_object_mut().into_iter().flat_map(|plans| plans.values_mut()) {
        if let Some(features) = plan.get_mut("features").and_then(Value::as_array_mut) {
            features.retain(|feature| feature != BANK_CONNECTION_FEATURE);
        }
    }

    plans
}

/// The timezones that place an anonymous visitor in the latam price.
pub fn latam_timezones() -> &'static [&'static str] {
    LATAM_TIMEZONES
}

/// The currencies of Latin America, which decide when the timezone names no country.
const LATAM_CURRENCIES: &[&str] = &[
    "MXN", "COP", "CLP", "ARS", "PEN", "BRL", "UYU", "PYG", "BOB", "VES", "GTQ", "HNL", "NIO", "CRC", "DOP", "CUP",
];

/// Whether someone with this timezone and currency signs up from Latin America:
/// `PricingRegion::isLatam()`. The timezone's country decides; without one, the currency does.
pub fn is_latam(timezone: Option<&str>, currency: &str) -> bool {
    match timezone.filter(|timezone| crate::support::timezone::country_of(timezone).is_some()) {
        Some(timezone) => LATAM_TIMEZONES.contains(&timezone),
        None => LATAM_CURRENCIES.contains(&currency.to_uppercase().as_str()),
    }
}

/// The tier a user with this `price_arm` is quoted: `User::offeredPriceTier()`.
pub fn offered_tier(subscriptions: &Subscriptions, price_arm: Option<&str>) -> &'static str {
    if subscriptions.latam_pricing && price_arm == Some(LATAM_TIER) {
        LATAM_TIER
    } else {
        DEFAULT_TIER
    }
}

/// The second offer's discount, quoted from the coupon `stripe:ensure-launch-coupons` creates:
/// `SecondOfferDiscount::quote()`.
pub fn second_offer_discount(subscriptions: &Subscriptions) -> Option<Value> {
    (!subscriptions.second_offer_coupon.trim().is_empty())
        .then(|| json!({ "percentOff": SECOND_OFFER_PERCENT_OFF, "months": SECOND_OFFER_MONTHS }))
}

/// The lookup keys of `tier`'s plans, monthly then yearly: `array_column(PriceTiers::plansFor($tier),
/// 'stripe_lookup_key')`.
#[must_use]
pub fn lookup_keys(tier: &str) -> [&'static str; 2] {
    ["monthly", "yearly"].map(|plan| lookup_key(plan, tier))
}

/// The plan `key` names, or none.
#[must_use]
pub fn known_plan(key: &str) -> Option<&'static str> {
    PLANS.iter().copied().find(|plan| *plan == key)
}

/// The Stripe lookup key a plan charges at a tier.
#[must_use]
// @parity config:subscriptions.plans.monthly.stripe_lookup_key
// @parity config:subscriptions.plans.yearly.stripe_lookup_key
pub fn lookup_key(plan: &str, tier: &str) -> &'static str {
    tier_price(plan, tier).stripe_lookup_key
}

/// The Stripe lookup keys of every tier's plans.
#[must_use]
pub fn every_lookup_key() -> Vec<&'static str> {
    TIERS.into_iter().flat_map(lookup_keys).collect()
}

/// The tier and the plan a Stripe lookup key charges, or none for one no tier declares:
/// `PriceTiers::tierOfLookupKey()`.
#[must_use]
pub fn plan_of_lookup_key(lookup_key: &str) -> Option<(&'static str, &'static str)> {
    TIERS
        .into_iter()
        .flat_map(|tier| PLANS.iter().map(move |plan| (tier, *plan)))
        .find(|(tier, plan)| tier_price(plan, tier).stripe_lookup_key == lookup_key)
}

/// What a plan charges at a tier.
#[must_use]
pub fn price(plan: &str, tier: &str) -> f64 {
    tier_price(plan, tier).price
}

/// What a plan charges at a tier and how often, as the billing screens show it.
#[must_use]
pub fn quote(plan: &str, tier: &str) -> Value {
    json!({ "price": price(plan, tier), "billing_period": terms(plan).billing_period })
}

/// How often a plan bills: `month` or `year`.
#[must_use]
pub fn billing_period(plan: &str) -> &'static str {
    terms(plan).billing_period
}

/// What a plan is called.
#[must_use]
pub fn name(plan: &str) -> &'static str {
    terms(plan).name
}

/// The days of trial a checkout of the plan starts with.
#[must_use]
pub fn trial_days(plan: &str) -> i64 {
    terms(plan).trial_days
}

/// What a plan is whatever its price.
struct Terms {
    name: &'static str,
    billing_period: &'static str,
    trial_days: i64,
}

fn terms(plan: &str) -> Terms {
    match plan {
        "monthly" => Terms {
            name: "Standard Monthly",
            billing_period: "month",
            trial_days: 7,
        },
        _ => Terms {
            name: "Standard Yearly",
            billing_period: "year",
            trial_days: 14,
        },
    }
}

fn plan_at(plan: &str, tier: &str) -> Value {
    let terms = terms(plan);
    let price = tier_price(plan, tier);

    json!({
        "name": terms.name,
        "price": price.price,
        "original_price": price.original_price,
        "stripe_lookup_key": price.stripe_lookup_key,
        "billing_period": terms.billing_period,
        "trial_days": terms.trial_days,
        "features": FEATURES,
    })
}

/// # Panics
///
/// Panics on a tier nobody declares, as `PriceTiers::plansFor()` throws: a mistyped tier must not
/// charge anyone the default price.
fn tier_price(plan: &str, tier: &str) -> TierPrice {
    match (tier, plan) {
        (LATAM_TIER, "monthly") => TierPrice {
            price: 3.99,
            original_price: None,
            stripe_lookup_key: "whisper_pro_latam_monthly",
        },
        (LATAM_TIER, _) => TierPrice {
            price: 23.88,
            original_price: Some(47.88),
            stripe_lookup_key: "whisper_pro_latam_yearly",
        },
        (LOW_TIER, "monthly") => TierPrice {
            price: 3.99,
            original_price: None,
            stripe_lookup_key: "whisper_pro_monthly",
        },
        (LOW_TIER, _) => TierPrice {
            price: 23.88,
            original_price: Some(47.88),
            stripe_lookup_key: "whisper_pro_yearly",
        },
        (DEFAULT_TIER, "monthly") => TierPrice {
            price: 8.99,
            original_price: None,
            stripe_lookup_key: "whisper_pro_monthly_high",
        },
        (DEFAULT_TIER, _) => TierPrice {
            price: 53.94,
            original_price: Some(107.88),
            stripe_lookup_key: "whisper_pro_yearly_high",
        },
        _ => panic!("Unknown price tier [{tier}]."),
    }
}

#[cfg(test)]
mod tests {
    use super::{DEFAULT_TIER, LATAM_TIER, LOW_TIER, is_latam, lookup_key, plan_of_lookup_key, plans, quote};
    use serde_json::json;

    #[test]
    #[should_panic(expected = "Unknown price tier [hgih].")]
    fn a_tier_nobody_declares_is_refused() {
        let _ = lookup_key("monthly", "hgih");
    }

    #[test]
    fn a_latin_american_timezone_is_latam_whatever_the_currency() {
        for (timezone, currency) in [
            ("America/Mexico_City", "MXN"),
            ("America/Bogota", "USD"),
            ("America/Guayaquil", "USD"),
            ("America/Argentina/Buenos_Aires", "EUR"),
            ("America/Sao_Paulo", "BRL"),
            ("America/Manaus", "USD"),
            ("America/Caracas", ""),
            ("America/Buenos_Aires", "USD"),
        ] {
            assert!(is_latam(Some(timezone), currency), "{timezone} in {currency}");
        }
    }

    #[test]
    fn the_rest_of_the_americas_and_the_world_are_not_latam() {
        for (timezone, currency) in [
            ("America/New_York", "USD"),
            ("America/Los_Angeles", "MXN"),
            ("America/Toronto", "CAD"),
            ("America/Nuuk", "DKK"),
            ("America/Miquelon", "EUR"),
            ("Atlantic/Bermuda", "USD"),
            ("Europe/Madrid", "MXN"),
            ("Europe/Madrid", "EUR"),
        ] {
            assert!(!is_latam(Some(timezone), currency), "{timezone} in {currency}");
        }
    }

    #[test]
    fn the_currency_decides_when_the_timezone_names_no_country() {
        for (timezone, currency, latam) in [
            (None, "COP", true),
            (None, "BRL", true),
            (None, "mxn", true),
            (None, "EUR", false),
            (None, "", false),
            (Some(""), "CLP", true),
            (Some("Not/AZone"), "ARS", true),
            (Some("Not/AZone"), "USD", false),
            (Some("UTC"), "PEN", true),
        ] {
            assert_eq!(is_latam(timezone, currency), latam, "{timezone:?} in {currency}");
        }
    }

    #[test]
    fn a_lookup_key_tells_the_tier_and_the_plan() {
        for (key, expected) in [
            ("whisper_pro_monthly_high", Some((DEFAULT_TIER, "monthly"))),
            ("whisper_pro_yearly_high", Some((DEFAULT_TIER, "yearly"))),
            ("whisper_pro_monthly", Some((LOW_TIER, "monthly"))),
            ("whisper_pro_yearly", Some((LOW_TIER, "yearly"))),
            ("whisper_pro_latam_monthly", Some((LATAM_TIER, "monthly"))),
            ("whisper_pro_latam_yearly", Some((LATAM_TIER, "yearly"))),
            ("whisper_unknown", None),
        ] {
            assert_eq!(plan_of_lookup_key(key), expected, "{key}");
        }
    }

    #[test]
    fn a_tier_keeps_the_plans_terms_and_brings_its_own_prices() {
        let standard = plans(DEFAULT_TIER);

        for (tier, plan, price, original_price, lookup_key) in [
            (DEFAULT_TIER, "monthly", 8.99, None, "whisper_pro_monthly_high"),
            (DEFAULT_TIER, "yearly", 53.94, Some(107.88), "whisper_pro_yearly_high"),
            (LOW_TIER, "monthly", 3.99, None, "whisper_pro_monthly"),
            (LOW_TIER, "yearly", 23.88, Some(47.88), "whisper_pro_yearly"),
            (LATAM_TIER, "monthly", 3.99, None, "whisper_pro_latam_monthly"),
            (LATAM_TIER, "yearly", 23.88, Some(47.88), "whisper_pro_latam_yearly"),
        ] {
            let offered = &plans(tier)[plan];
            assert_eq!(offered["price"], json!(price), "{tier} {plan}");
            assert_eq!(offered["original_price"], json!(original_price), "{tier} {plan}");
            assert_eq!(offered["stripe_lookup_key"], lookup_key, "{tier} {plan}");
            for field in ["name", "billing_period", "trial_days", "features"] {
                assert_eq!(offered[field], standard[plan][field], "{tier} {plan} {field}");
            }
        }
        assert_eq!(
            quote("monthly", LOW_TIER),
            json!({ "price": 3.99, "billing_period": "month" })
        );
    }
}
