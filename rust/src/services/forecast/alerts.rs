//! `App\Services\Forecast\ForecastAlertEvaluator`: reads the projected months of one account for
//! the forecast's warnings. A month is a strong problem when its lowest balance falls below the
//! account's threshold, and a soft one when only the pessimistic minimum does. The strong month
//! reported is the lowest one; `level` is `ok` with no problem at all, or no threshold.

use laravel::time::civil::Date;
use serde::{Serialize, Serializer};

use crate::enums::{AccountType, ForecastAlertLevel};
use crate::services::forecast::accounts::is_liquid;
use crate::services::forecast::projector::ProjectedMonth;

/// What `evaluate()` returns. `level` is the worst problem, serialized `ok` when there is none.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AlertSummary {
    #[serde(serialize_with = "serialize_level")]
    pub level: Option<ForecastAlertLevel>,
    pub month: Option<String>,
    pub min: Option<i64>,
    pub min_date: Option<Date>,
    pub soft_months: Vec<String>,
}

/// The balance an account must stay above: the minimum its owner wants, else zero. Only a liquid
/// account (checking or savings) has one.
#[must_use]
pub fn threshold(account_type: AccountType, minimum_balance: Option<i64>) -> Option<i64> {
    is_liquid(account_type).then(|| minimum_balance.unwrap_or(0))
}

#[must_use]
pub fn evaluate(months: &[ProjectedMonth], threshold: Option<i64>) -> AlertSummary {
    let Some(threshold) = threshold else {
        return summary(None, Vec::new());
    };
    let strong = months
        .iter()
        .filter(|month| is_strong(month, threshold))
        .reduce(|lowest, month| if month.min < lowest.min { month } else { lowest });
    let soft_months = months
        .iter()
        .filter(|month| level_of(month, Some(threshold)) == Some(ForecastAlertLevel::Soft))
        .map(|month| month.month.clone())
        .collect();

    summary(strong, soft_months)
}

fn summary(strong: Option<&ProjectedMonth>, soft_months: Vec<String>) -> AlertSummary {
    let level = match (strong, soft_months.is_empty()) {
        (Some(_), _) => Some(ForecastAlertLevel::Strong),
        (None, false) => Some(ForecastAlertLevel::Soft),
        (None, true) => None,
    };

    AlertSummary {
        level,
        month: strong.map(|month| month.month.clone()),
        min: strong.map(|month| month.min),
        min_date: strong.and_then(|month| month.min_date),
        soft_months,
    }
}

/// The problem one month is, if any: what the stored alerts are kept by.
#[must_use]
pub fn level_of(month: &ProjectedMonth, threshold: Option<i64>) -> Option<ForecastAlertLevel> {
    let threshold = threshold?;
    if is_strong(month, threshold) {
        Some(ForecastAlertLevel::Strong)
    } else {
        (month.pessimistic_min < threshold).then_some(ForecastAlertLevel::Soft)
    }
}

/// How many of the months are a strong problem.
#[must_use]
pub fn strong_count(months: &[ProjectedMonth], threshold: Option<i64>) -> usize {
    threshold.map_or(0, |threshold| {
        months.iter().filter(|month| is_strong(month, threshold)).count()
    })
}

const fn is_strong(month: &ProjectedMonth, threshold: i64) -> bool {
    month.min < threshold
}

fn serialize_level<S: Serializer>(level: &Option<ForecastAlertLevel>, serializer: S) -> Result<S::Ok, S::Error> {
    match level {
        Some(level) => level.serialize(serializer),
        None => serializer.serialize_str("ok"),
    }
}
