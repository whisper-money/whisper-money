//! The `forecast_recurring_drops` table: `App\Models\ForecastRecurringDrop`.

use laravel::model::{BelongsTo, Draft, Faker, Hooks, IntoCreate, create, factory, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;

use crate::models::concerns::{self, BelongsToSpace};
use crate::models::{ForecastEstimateAdjustment, User, fake_charge_key, model_date};

/// A row of `forecast_recurring_drops`: a recurring charge the user dropped, and the estimate
/// adjustment that took it out of the forecast. Serializes without `space_id`.
#[model(hooks)]
pub struct ForecastRecurringDrop {
    pub id: Uuid,
    pub user_id: Uuid,
    #[serde(skip)]
    pub space_id: Option<Uuid>,
    pub forecast_estimate_adjustment_id: Uuid,
    pub charge_key: String,
    pub reduction: i64,
    pub adjustment_amount: i64,
    #[default]
    pub created_adjustment: bool,
    #[serde(serialize_with = "model_date::serialize")]
    pub created_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub updated_at: Option<Timestamp>,

    #[belongs_to]
    pub user: BelongsTo<User>,
    #[belongs_to(foreign_key = "forecast_estimate_adjustment_id")]
    pub adjustment: BelongsTo<ForecastEstimateAdjustment>,
}

impl Hooks for ForecastRecurringDrop {
    async fn creating(draft: &mut Draft<Self>) -> laravel::Result<()> {
        concerns::fill_default_space(draft).await
    }
}

impl BelongsToSpace for ForecastRecurringDrop {
    const USER_ID: laravel::model::Column<Self, Uuid> = Self::user_id;
    const SPACE_ID: laravel::model::Column<Self, Option<Uuid>> = Self::space_id;
}

/// `Database\Factories\ForecastRecurringDropFactory`. Pass the owner with `.recycle(&user)` so the
/// adjustment is theirs too.
#[factory(ForecastRecurringDrop)]
pub struct ForecastRecurringDropFactory;

impl ForecastRecurringDropFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<ForecastRecurringDrop> {
        create!(ForecastRecurringDrop {
            user: User::factory(),
            adjustment: ForecastEstimateAdjustment::factory(),
            charge_key: fake_charge_key(fake),
            reduction: fake.number(500..=5000_i64),
            adjustment_amount: fake.number(0..=50_000_i64),
            created_adjustment: true,
        })
    }
}
