//! The `forecast_estimate_adjustments` table: `App\Models\ForecastEstimateAdjustment`.

use laravel::model::{BelongsTo, Draft, Faker, Hooks, IntoCreate, create, factory, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;
use laravel::time::civil::Date;

use crate::enums::{CategoryType, ForecastEstimateKind};
use crate::models::concerns::{self, BelongsToSpace, SoftDeletes};
use crate::models::{Account, Category, User, model_date};

/// A row of `forecast_estimate_adjustments`: the user's own monthly figure for a category (or the
/// whole account) from `starts_on`, replacing the estimate the forecast would make. Serializes
/// without `space_id`.
#[model(hooks)]
pub struct ForecastEstimateAdjustment {
    pub id: Uuid,
    pub user_id: Uuid,
    #[serde(skip)]
    pub space_id: Option<Uuid>,
    pub account_id: Uuid,
    pub category_id: Option<Uuid>,
    #[default]
    pub kind: ForecastEstimateKind,
    pub starts_on: Date,
    pub ends_on: Option<Date>,
    pub amount: i64,
    #[serde(serialize_with = "model_date::serialize")]
    pub created_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub updated_at: Option<Timestamp>,

    #[belongs_to]
    pub user: BelongsTo<User>,
    /// The account, deleted or not, as a required relation always has its row.
    #[belongs_to]
    pub account: BelongsTo<Account>,
    #[belongs_to(filter = Category::not_deleted())]
    pub category: BelongsTo<Option<Category>>,
}

impl Hooks for ForecastEstimateAdjustment {
    async fn creating(draft: &mut Draft<Self>) -> laravel::Result<()> {
        concerns::fill_default_space(draft).await
    }
}

impl BelongsToSpace for ForecastEstimateAdjustment {
    const USER_ID: laravel::model::Column<Self, Uuid> = Self::user_id;
    const SPACE_ID: laravel::model::Column<Self, Option<Uuid>> = Self::space_id;
}

// @parity policy:App\Policies\ForecastEstimateAdjustmentPolicy
concerns::handles_forecast_ownership!(ForecastEstimateAdjustmentPolicy for ForecastEstimateAdjustment, owner: |row| Some(row.user_id));

/// `Database\Factories\ForecastEstimateAdjustmentFactory`: an expense figure from this month. Pass
/// the owner with `.recycle(&user)` so the account and category are theirs too. PHP derives `kind`
/// from a category of any type; here the category is an expense one, so `kind` always matches it.
#[factory(ForecastEstimateAdjustment)]
pub struct ForecastEstimateAdjustmentFactory;

impl ForecastEstimateAdjustmentFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<ForecastEstimateAdjustment> {
        create!(ForecastEstimateAdjustment {
            user: User::factory(),
            account: Account::factory(),
            category: Category::factory().state(|category, _| category.r#type(CategoryType::Expense)),
            kind: ForecastEstimateKind::Expense,
            starts_on: laravel::now().date().first_of_month(),
            amount: fake.number(1000..=100_000_i64),
        })
    }
}
