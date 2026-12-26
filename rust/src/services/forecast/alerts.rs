//! `App\Services\Forecast\ForecastAlertEvaluator`: reads the projected months of one account for
//! the forecast's warnings. A month is a strong problem when its lowest balance falls below the
//! account's threshold, and a soft one when only the pessimistic minimum does. The strong month
//! reported is the lowest one; `level` is `ok` with no problem at all, or no threshold.

use laravel::str::Uuid;
use laravel::time::civil::Date;
use serde::{Serialize, Serializer};

use crate::enums::{AccountType, ForecastAlertLevel};
use crate::services::forecast::accounts::is_liquid;
use crate::services::forecast::context::AlertCause;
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

/// `Data\ForecastAlertFinding`: a low-balance problem found in one account's projected month.
/// `below_minimum` tells a balance that stays above zero but under the minimum the owner wants to
/// keep from one that goes below zero. A strong finding also carries what the dashboard's card
/// says about it: the lowest balance, the day it falls on and the charges behind it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForecastAlertFinding {
    pub account_id: Uuid,
    /// `Y-m`.
    pub month: String,
    pub level: ForecastAlertLevel,
    pub below_minimum: bool,
    pub lowest_balance: Option<i64>,
    pub lowest_on: Option<Date>,
    pub causes: Vec<AlertCause>,
}

impl ForecastAlertFinding {
    #[must_use]
    pub const fn soft(account_id: Uuid, month: String, below_minimum: bool) -> Self {
        Self {
            account_id,
            month,
            level: ForecastAlertLevel::Soft,
            below_minimum,
            lowest_balance: None,
            lowest_on: None,
            causes: Vec::new(),
        }
    }

    #[must_use]
    pub const fn strong(
        account_id: Uuid,
        below_minimum: bool,
        lowest_balance: i64,
        lowest_on: Option<Date>,
        causes: Vec<AlertCause>,
        month: String,
    ) -> Self {
        Self {
            account_id,
            month,
            level: ForecastAlertLevel::Strong,
            below_minimum,
            lowest_balance: Some(lowest_balance),
            lowest_on,
            causes,
        }
    }

    /// The key a stored alert is found by: one per account and month.
    #[must_use]
    pub fn key(&self) -> String {
        alert_key(self.account_id, &self.month)
    }

    /// `ForecastAlert::detailsFrom()`: what the alert keeps of the finding for the dashboard's card.
    #[must_use]
    pub fn details(&self) -> (Option<i64>, Option<Date>, Option<serde_json::Value>) {
        let causes = self
            .causes
            .iter()
            .map(|cause| serde_json::json!({ "name": cause.name, "amount": cause.amount }))
            .collect();

        (
            self.lowest_balance,
            self.lowest_on,
            Some(serde_json::Value::Array(causes)),
        )
    }
}

/// `ForecastAlertFinding::keyFor()`: the key of an account's alert for a `Y-m` month, which
/// pairs a stored alert with the finding for the same account and month.
#[must_use]
pub fn alert_key(account_id: Uuid, month: &str) -> String {
    format!("{account_id}|{month}")
}
