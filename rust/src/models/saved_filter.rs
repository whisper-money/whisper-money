//! The `saved_filters` table: `App\Models\SavedFilter`.

use laravel::model::{BelongsTo, Draft, Faker, Hooks, IntoCreate, create, factory, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;

use crate::enums::AnalysisMode;
use crate::models::concerns::{self, BelongsToSpace};
use crate::models::{Space, User};

/// A row of `saved_filters`: a named set of transaction filters, with the analysis it opens with.
/// It serializes as `id`, `name`, `filters`, `analysis_days` and `analysis_mode`.
#[model(hooks)]
pub struct SavedFilter {
    pub id: Uuid,
    #[serde(skip)]
    pub user_id: Uuid,
    pub name: String,
    pub filters: serde_json::Value,
    pub analysis_days: Option<u32>,
    pub analysis_mode: Option<AnalysisMode>,
    #[serde(skip)]
    pub created_at: Option<Timestamp>,
    #[serde(skip)]
    pub updated_at: Option<Timestamp>,
    #[serde(skip)]
    pub space_id: Option<Uuid>,

    #[belongs_to]
    pub user: BelongsTo<User>,
    #[belongs_to]
    pub space: BelongsTo<Option<Space>>,
}

impl Hooks for SavedFilter {
    async fn creating(draft: &mut Draft<Self>) -> laravel::Result<()> {
        concerns::fill_default_space(draft).await
    }
}

impl BelongsToSpace for SavedFilter {
    const USER_ID: laravel::model::Column<Self, Uuid> = Self::user_id;
    const SPACE_ID: laravel::model::Column<Self, Option<Uuid>> = Self::space_id;
}

/// `Database\Factories\SavedFilterFactory`.
#[factory(SavedFilter)]
pub struct SavedFilterFactory;

impl SavedFilterFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<SavedFilter> {
        let filters = serde_json::json!({
            "category_ids": [],
            "account_ids": [],
            "label_ids": [],
            "search": fake.word(),
        });

        create!(SavedFilter {
            user: User::factory(),
            name: format!("{} {}", fake.word(), fake.unique().word()),
            filters,
        })
    }
}
