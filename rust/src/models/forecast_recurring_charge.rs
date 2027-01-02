//! The `forecast_recurring_charges` table.

use laravel::model::{BelongsTo, Draft, Hooks, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;
use laravel::time::civil::Date;

use crate::enums::ForecastFrequency;
use crate::models::concerns::{self, BelongsToSpace};
use crate::models::{Account, User, model_date};

/// A row of `forecast_recurring_charges`: a recurring charge the user created, known by its main
/// concept (`fingerprint`, whose key is `charge_key`). Its other concepts are links in
/// [`ForecastRecurringLink`](crate::models::ForecastRecurringLink) and its kind is a
/// [`ForecastRecurringKind`](crate::models::ForecastRecurringKind). `amount` is positive, in minor
/// units. `last_charged_on` is its last payment when `next_charge_on` was saved: later ones move
/// the next date on. Serializes without `space_id`, which is `NOT NULL`.
#[model(hooks)]
pub struct ForecastRecurringCharge {
    pub id: Uuid,
    pub user_id: Uuid,
    #[serde(skip)]
    pub space_id: Option<Uuid>,
    pub account_id: Uuid,
    pub charge_key: String,
    pub fingerprint: String,
    pub name: String,
    pub frequency: ForecastFrequency,
    pub amount: i64,
    pub next_charge_on: Date,
    pub last_charged_on: Date,
    #[serde(serialize_with = "model_date::serialize")]
    pub created_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub updated_at: Option<Timestamp>,

    #[belongs_to]
    pub user: BelongsTo<User>,
    #[belongs_to]
    pub account: BelongsTo<Account>,
}

impl Hooks for ForecastRecurringCharge {
    async fn creating(draft: &mut Draft<Self>) -> laravel::Result<()> {
        concerns::fill_default_space(draft).await
    }
}

impl BelongsToSpace for ForecastRecurringCharge {
    const USER_ID: laravel::model::Column<Self, Uuid> = Self::user_id;
    const SPACE_ID: laravel::model::Column<Self, Option<Uuid>> = Self::space_id;
}
