//! The `forecast_recurring_views` table: `App\Models\ForecastRecurringView`.

use laravel::model::{BelongsTo, Draft, Faker, Hooks, IntoCreate, create, factory, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;

use crate::models::concerns::{self, BelongsToSpace};
use crate::models::{User, fake_charge_key, model_date};

/// A row of `forecast_recurring_views`: when the user last saw a recurring charge, so a new one can
/// be flagged. It has no timestamps, and serializes without `space_id`. Unlike the other forecast
/// tables its `space_id` is `NOT NULL`; it stays an `Option` for [`BelongsToSpace`], and the
/// `creating` hook fills it from the owner's current space.
#[model(hooks)]
pub struct ForecastRecurringView {
    pub id: Uuid,
    pub user_id: Uuid,
    #[serde(skip)]
    pub space_id: Option<Uuid>,
    pub charge_key: String,
    #[serde(serialize_with = "model_date::serialize_required")]
    pub seen_at: Timestamp,

    #[belongs_to]
    pub user: BelongsTo<User>,
}

impl Hooks for ForecastRecurringView {
    async fn creating(draft: &mut Draft<Self>) -> laravel::Result<()> {
        concerns::fill_default_space(draft).await
    }
}

impl BelongsToSpace for ForecastRecurringView {
    const USER_ID: laravel::model::Column<Self, Uuid> = Self::user_id;
    const SPACE_ID: laravel::model::Column<Self, Option<Uuid>> = Self::space_id;
}

/// `Database\Factories\ForecastRecurringViewFactory`: seen now, in the owner's current space.
#[factory(ForecastRecurringView)]
pub struct ForecastRecurringViewFactory;

impl ForecastRecurringViewFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<ForecastRecurringView> {
        create!(ForecastRecurringView {
            user: User::factory(),
            charge_key: fake_charge_key(fake),
            seen_at: laravel::now().timestamp(),
        })
    }
}
