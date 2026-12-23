use laravel::prelude::*;
use laravel::time::ToSpan;
use laravel::time::civil::Date;
use serde::{Deserialize, Serialize};

use crate::enums::CategoryType;

/// A strong alert: the expected minimum balance drops below zero (or below the account's desired
/// minimum). A soft one: only the pessimistic case does. Stored in `forecast_alerts.level`.
// @parity enum:App\Enums\ForecastAlertLevel
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum ForecastAlertLevel {
    Strong,
    Soft,
}

/// How sure the forecast is about a line: `review` asks the user to check it.
// @parity enum:App\Enums\ForecastConfidence
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum ForecastConfidence {
    High,
    Review,
}

/// Where the estimated rest of a category comes from: the median of recent months, a budget that
/// fits the category, or the user's own figure.
// @parity enum:App\Enums\ForecastEstimateBasis
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum ForecastEstimateBasis {
    Median,
    Budget,
    Adjustment,
}

/// The side of the cashflow an estimate adjustment is on. Stored in
/// `forecast_estimate_adjustments.kind`.
// @parity enum:App\Enums\ForecastEstimateKind
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum ForecastEstimateKind {
    Income,
    #[default]
    Expense,
}

impl ForecastEstimateKind {
    /// Income for an income category, spend for any other (or none).
    #[must_use]
    pub fn for_category_type(category_type: Option<CategoryType>) -> Self {
        if category_type == Some(CategoryType::Income) {
            Self::Income
        } else {
            Self::Expense
        }
    }
}

/// Why a transaction is left out of the estimated spend.
// @parity enum:App\Enums\ForecastExclusionReason
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum ForecastExclusionReason {
    OneOff,
}

/// How often a forecast line happens. Stored in `forecast_items.frequency`.
// @parity enum:App\Enums\ForecastFrequency
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum ForecastFrequency {
    Weekly,
    Monthly,
    Bimonthly,
    Quarterly,
    Semiannual,
    Yearly,
    Once,
}

impl ForecastFrequency {
    /// Months between two occurrences; `None` for a line that happens once or repeats weekly.
    #[must_use]
    pub const fn months(self) -> Option<i32> {
        match self {
            Self::Monthly => Some(1),
            Self::Bimonthly => Some(2),
            Self::Quarterly => Some(3),
            Self::Semiannual => Some(6),
            Self::Yearly => Some(12),
            Self::Weekly | Self::Once => None,
        }
    }

    /// How many times a year the line happens; `None` for a line that happens once.
    #[must_use]
    pub const fn per_year(self) -> Option<i32> {
        match (self, self.months()) {
            (Self::Weekly, _) => Some(52),
            (_, Some(months)) => Some(12 / months),
            (_, None) => None,
        }
    }

    /// The date of the occurrence `period` steps after `anchor`, a month step clamped to a short
    /// month (`ForecastCalendar`); `None` for a line that happens once.
    #[must_use]
    pub fn occurrence(self, anchor: Date, period: i32) -> Option<Date> {
        if self == Self::Weekly {
            return Some(anchor.saturating_add((i64::from(period) * 7).days()));
        }

        self.months()
            .map(|months| anchor.saturating_add((period * months).months()))
    }
}

/// Whether a forecast line repeats or happens once. Stored in `forecast_items.kind`.
// @parity enum:App\Enums\ForecastItemKind
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum ForecastItemKind {
    Recurring,
    OneOff,
}

impl ForecastItemKind {
    /// The kind a frequency gives a line.
    #[must_use]
    pub const fn for_frequency(frequency: ForecastFrequency) -> Self {
        match frequency {
            ForecastFrequency::Once => Self::OneOff,
            _ => Self::Recurring,
        }
    }
}

/// Where a forecast line came from. Stored in `forecast_items.source`.
// @parity enum:App\Enums\ForecastItemSource
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum ForecastItemSource {
    Detected,
    Manual,
    Suggested,
}

/// Who matched a transaction to a forecast occurrence. Stored in `forecast_matches.matched_by`.
// @parity enum:App\Enums\ForecastMatchedBy
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum ForecastMatchedBy {
    Auto,
    User,
}

/// The user's answer to "was it a one-off or does it repeat?" about a spike.
// @parity enum:App\Enums\ForecastSpikeAnswer
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum ForecastSpikeAnswer {
    OneOff,
    Repeats,
}

/// The kind of forecast suggestion a user dismissed, so it isn't proposed again. `Kept` is no longer
/// written or read, and stays for the rows already stored. Stored in `forecast_dismissals.kind`.
// @parity enum:App\Enums\ForecastSuggestionKind
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum ForecastSuggestionKind {
    Recurring,
    Annual,
    Transfer,
    Spike,
    Kept,
}

/// What a recurring charge is to the user: a subscription they could cancel, a fixed cost they live
/// with, or not a recurring charge at all, which only the user can say and which takes the charge
/// out of the list. Stored in `forecast_recurring_kinds.kind`.
// @parity enum:App\Enums\RecurringChargeKind
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum RecurringChargeKind {
    Subscription,
    Fixed,
    NotRecurring,
}

/// Who set a recurring charge's kind. Stored in `forecast_recurring_kinds.source`.
// @parity enum:App\Enums\RecurringChargeKindSource
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum RecurringChargeKindSource {
    #[default]
    User,
    Ai,
}
