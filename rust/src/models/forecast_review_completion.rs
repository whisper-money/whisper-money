//! The `forecast_review_completions` table: `App\Models\ForecastReviewCompletion`.

use laravel::model::{BelongsTo, Draft, Faker, Hooks, IntoCreate, create, factory, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;

use crate::models::concerns::{self, BelongsToSpace};
use crate::models::{User, model_date};

/// A row of `forecast_review_completions`: when the user finished reviewing the forecast's
/// suggestions. Serializes without `space_id`.
#[model(hooks)]
pub struct ForecastReviewCompletion {
    pub id: Uuid,
    pub user_id: Uuid,
    #[serde(skip)]
    pub space_id: Option<Uuid>,
    #[serde(serialize_with = "model_date::serialize_required")]
    pub completed_at: Timestamp,
    #[serde(serialize_with = "model_date::serialize")]
    pub created_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub updated_at: Option<Timestamp>,

    #[belongs_to]
    pub user: BelongsTo<User>,
}

impl Hooks for ForecastReviewCompletion {
    async fn creating(draft: &mut Draft<Self>) -> laravel::Result<()> {
        concerns::fill_default_space(draft).await
    }
}

impl BelongsToSpace for ForecastReviewCompletion {
    const USER_ID: laravel::model::Column<Self, Uuid> = Self::user_id;
    const SPACE_ID: laravel::model::Column<Self, Option<Uuid>> = Self::space_id;
}

/// `Database\Factories\ForecastReviewCompletionFactory`.
#[factory(ForecastReviewCompletion)]
pub struct ForecastReviewCompletionFactory;

impl ForecastReviewCompletionFactory {
    fn definition(_fake: &mut Faker) -> impl IntoCreate<ForecastReviewCompletion> {
        create!(ForecastReviewCompletion {
            user: User::factory(),
            completed_at: laravel::now().timestamp(),
        })
    }
}
