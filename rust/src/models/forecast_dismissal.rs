//! The `forecast_dismissals` table: `App\Models\ForecastDismissal`.

use laravel::model::{BelongsTo, Draft, Faker, Hooks, IntoCreate, create, factory, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;

use crate::enums::ForecastSuggestionKind;
use crate::models::concerns::{self, BelongsToSpace};
use crate::models::{User, model_date};

/// A row of `forecast_dismissals`: a suggestion the user dismissed, by its fingerprint, so it isn't
/// proposed again. Serializes without `space_id`.
#[model(hooks)]
pub struct ForecastDismissal {
    pub id: Uuid,
    pub user_id: Uuid,
    #[serde(skip)]
    pub space_id: Option<Uuid>,
    pub fingerprint: String,
    pub kind: ForecastSuggestionKind,
    #[serde(serialize_with = "model_date::serialize")]
    pub created_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub updated_at: Option<Timestamp>,

    #[belongs_to]
    pub user: BelongsTo<User>,
}

impl Hooks for ForecastDismissal {
    async fn creating(draft: &mut Draft<Self>) -> laravel::Result<()> {
        concerns::fill_default_space(draft).await
    }
}

impl BelongsToSpace for ForecastDismissal {
    const USER_ID: laravel::model::Column<Self, Uuid> = Self::user_id;
    const SPACE_ID: laravel::model::Column<Self, Option<Uuid>> = Self::space_id;
}

// @parity policy:App\Policies\ForecastDismissalPolicy
concerns::handles_forecast_ownership!(ForecastDismissalPolicy for ForecastDismissal, owner: |row| Some(row.user_id));

/// `Database\Factories\ForecastDismissalFactory`.
#[factory(ForecastDismissal)]
pub struct ForecastDismissalFactory;

impl ForecastDismissalFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<ForecastDismissal> {
        create!(ForecastDismissal {
            user: User::factory(),
            fingerprint: format!(
                "{} {} {}",
                fake.unique().word(),
                fake.unique().word(),
                fake.unique().word()
            ),
            kind: ForecastSuggestionKind::Recurring,
        })
    }
}
