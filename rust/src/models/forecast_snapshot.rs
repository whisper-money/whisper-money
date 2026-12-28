//! The `forecast_snapshots` table: `App\Models\ForecastSnapshot`.

use laravel::model::{BelongsTo, Draft, Faker, Hooks, IntoCreate, create, factory, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;
use laravel::time::civil::Date;

use crate::models::concerns::{self, BelongsToSpace};
use crate::models::{User, array_json, model_date};

/// A row of `forecast_snapshots`: the forecast as it stood when a month began, frozen so the month
/// can later be compared with what happened. Serializes without `space_id`.
#[model(hooks)]
pub struct ForecastSnapshot {
    pub id: Uuid,
    pub user_id: Uuid,
    #[serde(skip)]
    pub space_id: Option<Uuid>,
    pub month: Date,
    #[serde(serialize_with = "array_json::serialize")]
    pub payload: serde_json::Value,
    #[serde(serialize_with = "model_date::serialize_required")]
    pub frozen_at: Timestamp,
    #[serde(serialize_with = "model_date::serialize")]
    pub created_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub updated_at: Option<Timestamp>,

    #[belongs_to]
    pub user: BelongsTo<User>,
}

impl Hooks for ForecastSnapshot {
    async fn creating(draft: &mut Draft<Self>) -> laravel::Result<()> {
        concerns::fill_default_space(draft).await
    }
}

impl BelongsToSpace for ForecastSnapshot {
    const USER_ID: laravel::model::Column<Self, Uuid> = Self::user_id;
    const SPACE_ID: laravel::model::Column<Self, Option<Uuid>> = Self::space_id;
}

// @parity policy:App\Policies\ForecastSnapshotPolicy
concerns::handles_forecast_ownership!(ForecastSnapshotPolicy for ForecastSnapshot, owner: |row| Some(row.user_id));

/// `Database\Factories\ForecastSnapshotFactory`: this month, with an empty payload.
#[factory(ForecastSnapshot)]
pub struct ForecastSnapshotFactory;

impl ForecastSnapshotFactory {
    fn definition(_fake: &mut Faker) -> impl IntoCreate<ForecastSnapshot> {
        let now = laravel::now();

        create!(ForecastSnapshot {
            user: User::factory(),
            month: now.date().first_of_month(),
            payload: serde_json::json!([]),
            frozen_at: now.timestamp(),
        })
    }
}
