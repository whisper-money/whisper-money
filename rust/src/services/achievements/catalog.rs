//! `App\Services\Achievements\Catalog`, `Definition` and `Ladders`, with the enums the medals are
//! described by: the 59 medals in the order the progress screen draws them, and the money
//! thresholds of each currency.
//!
//! Keys are `track.position`, so a medal keeps its identity when a threshold moves, and a money
//! medal means the same rung for every currency. Names are English source strings, translated
//! where they are shown.

use std::collections::{HashMap, HashSet};

use serde::Serialize;

use crate::support::money::to_minor;

/// The tier assigned to each medal by hand (`App\Enums\AchievementRarity`).
// @parity enum:App\Enums\AchievementRarity partial
// Missing: `metal()` and `medalShape()`, which come with the medal card (C6b).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Rarity {
    Common,
    Uncommon,
    Rare,
    Epic,
}

impl Rarity {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Common => "common",
            Self::Uncommon => "uncommon",
            Self::Rare => "rare",
            Self::Epic => "epic",
        }
    }
}

/// What the number on a medal is, so the frontend knows how to write it
/// (`App\Enums\AchievementFigure`).
// @parity enum:App\Enums\AchievementFigure
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Figure {
    Money,
    Percent,
    Months,
    Weeks,
    Days,
    Count,
    None,
}

impl Figure {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Money => "money",
            Self::Percent => "percent",
            Self::Months => "months",
            Self::Weeks => "weeks",
            Self::Days => "days",
            Self::Count => "count",
            Self::None => "none",
        }
    }
}

/// One medal as the catalog describes it (`Definition`). Money medals carry no threshold: the
/// ladder of the reader's currency supplies it by position.
#[derive(Clone, Copy, Debug)]
pub struct Definition {
    pub key: &'static str,
    pub track: &'static str,
    pub tier: u8,
    pub rarity: Rarity,
    pub figure: Figure,
    pub icon: &'static str,
    pub name: &'static str,
    pub threshold: Option<i64>,
}

impl Definition {
    /// The ladder a money medal reads its threshold from (`ladder()`).
    #[must_use]
    pub fn ladder(&self) -> Option<Ladder> {
        match self.track {
            "monthly_saving" | "monthly_investing" => Some(Ladder::Monthly),
            "yearly_saving" => Some(Ladder::Yearly),
            "net_worth" => Some(Ladder::NetWorth),
            _ => None,
        }
    }
}

/// The tracks a visit run feeds, the only ones awarded off a column rather than a history
/// (`Catalog::VISIT_TRACKS`).
pub const VISIT_TRACKS: [&str; 2] = ["visits", "visit_weeks"];

/// Track keys and their English labels, in display order (`tracks()`).
pub const TRACKS: [(&str, &str); 13] = [
    ("visits", "Visit streaks"),
    ("visit_weeks", "Weekly visits"),
    ("transactions", "Transactions"),
    ("categorized", "Fully categorized"),
    ("hygiene", "Data hygiene"),
    ("monthly_saving", "Monthly saving"),
    ("monthly_investing", "Monthly investing"),
    ("yearly_saving", "Yearly saving"),
    ("net_worth", "Net worth"),
    ("safety", "Debt and safety"),
    ("streaks", "Saving streaks"),
    ("savings_rate", "Savings rate"),
    ("momentum", "Momentum"),
];

macro_rules! medal {
    ($key:literal, $track:literal, $tier:literal, $rarity:ident, $figure:ident, $icon:literal, $name:literal) => {
        medal!($key, $track, $tier, $rarity, $figure, $icon, $name, None)
    };
    ($key:literal, $track:literal, $tier:literal, $rarity:ident, $figure:ident, $icon:literal, $name:literal, $threshold:literal) => {
        medal!($key, $track, $tier, $rarity, $figure, $icon, $name, Some($threshold))
    };
    ($key:literal, $track:literal, $tier:literal, $rarity:ident, $figure:ident, $icon:literal, $name:literal, $threshold:expr) => {
        Definition {
            key: $key,
            track: $track,
            tier: $tier,
            rarity: Rarity::$rarity,
            figure: Figure::$figure,
            icon: $icon,
            name: $name,
            threshold: $threshold,
        }
    };
}

/// Every medal, in the order the progress screen draws them (`definitions()`).
#[rustfmt::skip]
pub const ALL: [Definition; 59] = [
    medal!("visits.1", "visits", 1, Common, Days, "calendar-days", "Visit streak", 3),
    medal!("visits.2", "visits", 2, Common, Days, "calendar-days", "Visit streak", 7),
    medal!("visits.3", "visits", 3, Uncommon, Days, "calendar-days", "Visit streak", 30),
    medal!("visits.4", "visits", 4, Rare, Days, "calendar-days", "Visit streak", 100),
    medal!("visits.5", "visits", 5, Epic, Days, "calendar-days", "Visit streak", 365),
    medal!("visit_weeks.1", "visit_weeks", 1, Common, Weeks, "calendar-range", "Weekly visit streak", 4),
    medal!("visit_weeks.2", "visit_weeks", 2, Uncommon, Weeks, "calendar-range", "Weekly visit streak", 12),
    medal!("visit_weeks.3", "visit_weeks", 3, Rare, Weeks, "calendar-range", "Weekly visit streak", 26),
    medal!("visit_weeks.4", "visit_weeks", 4, Epic, Weeks, "calendar-range", "Weekly visit streak", 52),
    medal!("transactions.1", "transactions", 1, Common, None, "plus", "First transaction"),
    medal!("transactions.2", "transactions", 2, Common, Count, "receipt", "Transactions recorded", 50),
    medal!("transactions.3", "transactions", 3, Uncommon, Count, "receipt", "Transactions recorded", 250),
    medal!("transactions.4", "transactions", 4, Rare, Count, "receipt", "Transactions recorded", 1000),
    medal!("transactions.5", "transactions", 5, Rare, Count, "receipt", "Transactions recorded", 2000),
    medal!("transactions.6", "transactions", 6, Epic, Count, "receipt", "Transactions recorded", 5000),
    medal!("transactions.7", "transactions", 7, Epic, Count, "receipt", "Transactions recorded", 10000),
    medal!("categorized.1", "categorized", 1, Common, Months, "tags", "Fully categorized", 1),
    medal!("categorized.2", "categorized", 2, Uncommon, Months, "tags", "Fully categorized", 3),
    medal!("categorized.3", "categorized", 3, Uncommon, Months, "tags", "Fully categorized", 6),
    medal!("categorized.4", "categorized", 4, Rare, Months, "tags", "Fully categorized", 12),
    medal!("categorized.5", "categorized", 5, Epic, Months, "tags", "Fully categorized", 24),
    medal!("hygiene.1", "hygiene", 1, Common, None, "calendar-check", "First closed month"),
    medal!("hygiene.2", "hygiene", 2, Common, None, "link", "First bank connected"),
    medal!("hygiene.3", "hygiene", 3, Uncommon, None, "layers", "3 connected accounts"),
    medal!("hygiene.4", "hygiene", 4, Uncommon, None, "zap", "First automation rule"),
    medal!("hygiene.5", "hygiene", 5, Common, None, "target", "First budget"),
    medal!("hygiene.6", "hygiene", 6, Rare, Money, "flag", "First savings goal reached"),
    medal!("monthly_saving.1", "monthly_saving", 1, Common, Money, "piggy-bank", "Saved in a month"),
    medal!("monthly_saving.2", "monthly_saving", 2, Uncommon, Money, "piggy-bank", "Saved in a month"),
    medal!("monthly_saving.3", "monthly_saving", 3, Rare, Money, "piggy-bank", "Saved in a month"),
    medal!("monthly_saving.4", "monthly_saving", 4, Epic, Money, "piggy-bank", "Saved in a month"),
    medal!("monthly_investing.1", "monthly_investing", 1, Common, Money, "trending-up", "Invested in a month"),
    medal!("monthly_investing.2", "monthly_investing", 2, Uncommon, Money, "trending-up", "Invested in a month"),
    medal!("monthly_investing.3", "monthly_investing", 3, Rare, Money, "trending-up", "Invested in a month"),
    medal!("monthly_investing.4", "monthly_investing", 4, Epic, Money, "trending-up", "Invested in a month"),
    medal!("yearly_saving.1", "yearly_saving", 1, Common, Money, "coins", "Saved in a year"),
    medal!("yearly_saving.2", "yearly_saving", 2, Uncommon, Money, "coins", "Saved in a year"),
    medal!("yearly_saving.3", "yearly_saving", 3, Rare, Money, "coins", "Saved in a year"),
    medal!("yearly_saving.4", "yearly_saving", 4, Epic, Money, "coins", "Saved in a year"),
    medal!("net_worth.1", "net_worth", 1, Common, Money, "landmark", "Net worth"),
    medal!("net_worth.2", "net_worth", 2, Uncommon, Money, "landmark", "Net worth"),
    medal!("net_worth.3", "net_worth", 3, Rare, Money, "landmark", "Net worth"),
    medal!("net_worth.4", "net_worth", 4, Epic, Money, "landmark", "Net worth"),
    medal!("net_worth.5", "net_worth", 5, Epic, Money, "landmark", "Net worth"),
    medal!("net_worth.6", "net_worth", 6, Epic, Money, "landmark", "Net worth"),
    medal!("net_worth.7", "net_worth", 7, Epic, Money, "landmark", "Net worth"),
    medal!("safety.1", "safety", 1, Rare, None, "circle-check", "Loan paid off"),
    medal!("safety.2", "safety", 2, Rare, Months, "shield-check", "Emergency fund", 3),
    medal!("safety.3", "safety", 3, Epic, Months, "shield-check", "Emergency fund", 6),
    medal!("streaks.1", "streaks", 1, Common, Months, "flame", "Saving streak", 3),
    medal!("streaks.2", "streaks", 2, Uncommon, Months, "flame", "Saving streak", 6),
    medal!("streaks.3", "streaks", 3, Rare, Months, "flame", "Saving streak", 12),
    medal!("streaks.4", "streaks", 4, Epic, Months, "flame", "Saving streak", 24),
    medal!("savings_rate.1", "savings_rate", 1, Common, Percent, "percent", "Savings rate", 20),
    medal!("savings_rate.2", "savings_rate", 2, Uncommon, Percent, "percent", "Savings rate", 30),
    medal!("savings_rate.3", "savings_rate", 3, Rare, Percent, "percent", "Savings rate", 50),
    medal!("savings_rate.4", "savings_rate", 4, Epic, Percent, "percent", "Savings rate", 75),
    medal!("momentum.1", "momentum", 1, Uncommon, Money, "arrow-up-right", "Beat your 6-month average"),
    medal!("momentum.2", "momentum", 2, Rare, Percent, "chart-line", "Net worth in a year", 10),
];

/// The medal with this key (`find()`).
#[must_use]
pub fn find(key: &str) -> Option<&'static Definition> {
    ALL.iter().find(|definition| definition.key == key)
}

/// The threshold of a medal with a fixed one, `0` otherwise (`Evaluator::threshold`).
#[must_use]
pub fn threshold(key: &str) -> i64 {
    find(key).and_then(|definition| definition.threshold).unwrap_or(0)
}

/// The rungs of one track, in order (`tiers()`).
#[must_use]
pub fn tiers(track: &str) -> Vec<u8> {
    let mut tiers: Vec<u8> = ALL
        .iter()
        .filter(|definition| definition.track == track)
        .map(|definition| definition.tier)
        .collect();
    tiers.sort_unstable();
    tiers
}

/// The medals of one track, in catalog order.
pub fn of_track(track: &str) -> impl Iterator<Item = &'static Definition> + use<'_> {
    ALL.iter().filter(move |definition| definition.track == track)
}

/// The rung of each track that is next to fall, the first one not earned; a finished track is
/// absent (`next()`).
#[must_use]
pub fn next(earned: &HashSet<String>) -> HashMap<&'static str, &'static Definition> {
    let mut next = HashMap::new();
    for definition in &ALL {
        if !earned.contains(definition.key) {
            next.entry(definition.track).or_insert(definition);
        }
    }
    next
}

/// The three money ladders (`Ladders`), configured per currency in major units.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ladder {
    Monthly,
    Yearly,
    NetWorth,
}

/// `achievements.fallback_currency`: what a currency without a ladder is measured in.
// @parity config:achievements.fallback_currency
pub const FALLBACK_CURRENCY: &str = "USD";

/// `achievements.ladders`: per currency, the `monthly`, `yearly` and `net_worth` rungs in major
/// units, scaled to what a salary buys locally rather than to the exchange rate.
// @parity config:achievements.ladders
#[rustfmt::skip]
const LADDERS: [CurrencyLadders; 7] = [
    ("USD", [100, 1000, 2500, 5000], [1200, 6000, 12000, 24000], [10000, 25000, 50000, 100_000, 250_000, 500_000, 1_000_000]),
    ("EUR", [100, 1000, 2500, 5000], [1200, 6000, 12000, 24000], [10000, 25000, 50000, 100_000, 250_000, 500_000, 1_000_000]),
    ("MXN", [1000, 10000, 25000, 50000], [12000, 60000, 120_000, 240_000], [100_000, 250_000, 500_000, 1_000_000, 2_500_000, 5_000_000, 10_000_000]),
    ("COP", [200_000, 2_000_000, 5_000_000, 10_000_000], [2_400_000, 12_000_000, 24_000_000, 48_000_000], [20_000_000, 50_000_000, 100_000_000, 200_000_000, 500_000_000, 1_000_000_000, 2_000_000_000]),
    ("ARS", [75000, 750_000, 2_000_000, 4_000_000], [1_000_000, 5_000_000, 10_000_000, 20_000_000], [10_000_000, 25_000_000, 50_000_000, 100_000_000, 250_000_000, 500_000_000, 1_000_000_000]),
    ("PEN", [200, 2000, 5000, 10000], [2400, 12000, 24000, 48000], [20000, 50000, 100_000, 200_000, 500_000, 1_000_000, 2_000_000]),
    ("CLP", [50000, 500_000, 1_200_000, 2_500_000], [600_000, 3_000_000, 6_000_000, 12_000_000], [5_000_000, 10_000_000, 25_000_000, 50_000_000, 100_000_000, 250_000_000, 500_000_000]),
];

/// A currency and its monthly, yearly and net worth rungs.
type CurrencyLadders = (&'static str, [i64; 4], [i64; 4], [i64; 7]);

/// The currencies with a ladder of their own.
pub fn ladder_currencies() -> impl Iterator<Item = &'static str> {
    LADDERS.iter().map(|(code, ..)| *code)
}

/// The currency a reader's figures are measured in: their own when a ladder exists for it, the
/// fallback otherwise (`currencyFor()`).
#[must_use]
pub fn currency_for(currency: &str) -> &'static str {
    let currency = currency.to_uppercase();

    LADDERS
        .iter()
        .find(|(code, ..)| *code == currency)
        .map_or(FALLBACK_CURRENCY, |(code, ..)| code)
}

/// The ascending thresholds of a ladder, in the minor units of the currency it is measured in
/// (`rungs()`).
#[must_use]
#[allow(clippy::cast_precision_loss, reason = "major-unit thresholds fit an f64")]
pub fn rungs(ladder: Ladder, currency: &str) -> Vec<i64> {
    let currency = currency_for(currency);
    let Some((_, monthly, yearly, net_worth)) = LADDERS.iter().find(|(code, ..)| *code == currency) else {
        return Vec::new();
    };
    let major: &[i64] = match ladder {
        Ladder::Monthly => monthly,
        Ladder::Yearly => yearly,
        Ladder::NetWorth => net_worth,
    };

    major.iter().map(|value| to_minor(*value as f64, currency)).collect()
}

/// The threshold of one rung, 1-based, or `None` past the top (`rung()`).
#[must_use]
pub fn rung(ladder: Ladder, tier: u8, currency: &str) -> Option<i64> {
    rungs(ladder, currency).get(usize::from(tier).checked_sub(1)?).copied()
}
