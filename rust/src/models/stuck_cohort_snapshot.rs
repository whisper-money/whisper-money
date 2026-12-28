use laravel::model::model;
use laravel::numeric::Decimal;
use laravel::time::Timestamp;
use laravel::time::civil::Date;

use crate::models::{decimal_number, model_date};

/// A row of `stuck_cohort_snapshots`: one day's share of onboarded users stuck before their first
/// transaction, for the admin chart.
#[model]
pub struct StuckCohortSnapshot {
    pub id: u64,
    #[serde(serialize_with = "model_date::serialize_day")]
    pub date: Date,
    pub onboarded_count: u32,
    pub stuck_count: u32,
    #[serde(serialize_with = "decimal_number::serialize")]
    pub stuck_pct: Decimal,
    #[serde(serialize_with = "model_date::serialize")]
    pub created_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub updated_at: Option<Timestamp>,
}
