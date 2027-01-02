//! The `forecast_recurring_links` table.

use laravel::model::{BelongsTo, Draft, Hooks, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;

use crate::enums::{RecurringLinkSource, RecurringLinkStatus};
use crate::models::concerns::{self, BelongsToSpace};
use crate::models::{Account, User, model_date};

/// A row of `forecast_recurring_links`: whether a concept (what the bank calls a payment in one
/// account) belongs to another one's recurring charge, and who said so. `concept_key` is the key
/// the concept would have as a charge of its own, and `charge_name` what the charge was called, for
/// when none of its own transactions are in the history any more. Serializes without `space_id`,
/// which is `NOT NULL` as in `forecast_recurring_views`.
#[model(hooks)]
pub struct ForecastRecurringLink {
    pub id: Uuid,
    pub user_id: Uuid,
    #[serde(skip)]
    pub space_id: Option<Uuid>,
    pub account_id: Uuid,
    pub charge_key: String,
    pub charge_fingerprint: String,
    pub charge_name: String,
    pub concept_key: String,
    pub fingerprint: String,
    pub name: String,
    pub status: RecurringLinkStatus,
    pub source: RecurringLinkSource,
    #[serde(serialize_with = "model_date::serialize")]
    pub created_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub updated_at: Option<Timestamp>,

    #[belongs_to]
    pub user: BelongsTo<User>,
    #[belongs_to]
    pub account: BelongsTo<Account>,
}

impl Hooks for ForecastRecurringLink {
    async fn creating(draft: &mut Draft<Self>) -> laravel::Result<()> {
        concerns::fill_default_space(draft).await
    }
}

impl BelongsToSpace for ForecastRecurringLink {
    const USER_ID: laravel::model::Column<Self, Uuid> = Self::user_id;
    const SPACE_ID: laravel::model::Column<Self, Option<Uuid>> = Self::space_id;
}
