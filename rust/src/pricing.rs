//! What the app charges: the PHP app's `config/subscriptions.php` plans, `App\Support\PriceTiers`
//! and `App\Support\PricingRegion`, as the pricing screens are handed them.

use serde_json::{Value, json};

use crate::config::subscriptions::Subscriptions;

/// The plan keys, in the order the pricing screens list them.
pub const PLANS: &[&str] = &["monthly", "yearly"];

/// The default price tier, which every plan is quoted at unless the user was placed in another.
pub const DEFAULT_TIER: &str = "high";

/// The regional price, offered to users detected in Latin America while it is on.
pub const LATAM_TIER: &str = "latam";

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
    (!subscriptions.second_offer_coupon.trim().is_empty()).then(|| json!({ "percentOff": 30, "months": 3 }))
}

/// The lookup keys of `tier`'s plans, monthly then yearly: `array_column(PriceTiers::plansFor($tier),
/// 'stripe_lookup_key')`. `low` is the legacy tier nobody is offered any more.
#[must_use]
pub fn lookup_keys(tier: &str) -> [&'static str; 2] {
    match tier {
        "low" => ["whisper_pro_monthly", "whisper_pro_yearly"],
        _ => ["monthly", "yearly"].map(|plan| tier_price(plan, tier).stripe_lookup_key),
    }
}

fn plan_at(plan: &str, tier: &str) -> Value {
    let (name, billing_period, trial_days) = match plan {
        "monthly" => ("Standard Monthly", "month", 7),
        _ => ("Standard Yearly", "year", 14),
    };
    let price = tier_price(plan, tier);

    json!({
        "name": name,
        "price": price.price,
        "original_price": price.original_price,
        "stripe_lookup_key": price.stripe_lookup_key,
        "billing_period": billing_period,
        "trial_days": trial_days,
        "features": FEATURES,
    })
}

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
        (_, "monthly") => TierPrice {
            price: 8.99,
            original_price: None,
            stripe_lookup_key: "whisper_pro_monthly_high",
        },
        _ => TierPrice {
            price: 53.94,
            original_price: Some(107.88),
            stripe_lookup_key: "whisper_pro_yearly_high",
        },
    }
}
