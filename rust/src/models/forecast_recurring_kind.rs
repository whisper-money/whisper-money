//! The `forecast_recurring_kinds` table: `App\Models\ForecastRecurringKind`. PHP has no factory
//! for it.

use laravel::model::{BelongsTo, Draft, Hooks, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;

use crate::enums::{RecurringChargeKind, RecurringChargeKindSource};
use crate::models::concerns::{self, BelongsToSpace};
use crate::models::{User, model_date};

/// A row of `forecast_recurring_kinds`: whether a recurring charge is a subscription or a fixed
/// cost, and who said so. Serializes without `space_id`.
#[model(hooks)]
pub struct ForecastRecurringKind {
    pub id: Uuid,
    pub user_id: Uuid,
    #[serde(skip)]
    pub space_id: Option<Uuid>,
    pub charge_key: String,
    pub kind: Option<RecurringChargeKind>,
    #[default]
    pub source: RecurringChargeKindSource,
    #[serde(serialize_with = "model_date::serialize")]
    pub created_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub updated_at: Option<Timestamp>,

    #[belongs_to]
    pub user: BelongsTo<User>,
}

impl Hooks for ForecastRecurringKind {
    async fn creating(draft: &mut Draft<Self>) -> laravel::Result<()> {
        concerns::fill_default_space(draft).await
    }
}

impl BelongsToSpace for ForecastRecurringKind {
    const USER_ID: laravel::model::Column<Self, Uuid> = Self::user_id;
    const SPACE_ID: laravel::model::Column<Self, Option<Uuid>> = Self::space_id;
}
