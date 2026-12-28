//! The `suggestion_runs` and `rule_suggestions` tables: `App\Models\SuggestionRun` and
//! `App\Models\RuleSuggestion`, the AI's proposals of automation rules.

use laravel::model::{BelongsTo, Faker, HasMany, IntoCreate, create, factory, model};
use laravel::numeric::Decimal;
use laravel::str::Uuid;
use laravel::time::Timestamp;

use crate::enums::{RuleSuggestionStatus, SuggestionRunStatus};
use crate::models::category_correction::fake_confidence;
use crate::models::concerns::SoftDeletes;
use crate::models::{Category, User, model_date, decimal_number};

/// A row of `suggestion_runs`: one pass of the AI over the user's uncategorized merchants.
#[model]
pub struct SuggestionRun {
    pub id: Uuid,
    pub user_id: Uuid,
    #[default]
    pub status: SuggestionRunStatus,
    #[default]
    pub transactions_considered: u32,
    #[default]
    pub merchants_considered: u32,
    #[default]
    pub suggestions_count: u32,
    pub error: Option<String>,
    #[serde(serialize_with = "model_date::serialize")]
    pub created_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub updated_at: Option<Timestamp>,

    #[belongs_to]
    pub user: BelongsTo<User>,
    #[has_many]
    pub suggestions: HasMany<RuleSuggestion>,
}

/// A row of `rule_suggestions`: a rule a run proposes, into an existing category or a new one.
#[model]
pub struct RuleSuggestion {
    pub id: Uuid,
    pub suggestion_run_id: Uuid,
    pub group_key: String,
    pub match_field: String,
    #[default]
    pub match_operator: String,
    pub match_token: String,
    pub proposed_category_id: Option<Uuid>,
    pub new_category_name: Option<String>,
    pub new_category_parent_id: Option<Uuid>,
    pub new_category_direction: Option<String>,
    #[default]
    #[serde(serialize_with = "decimal_number::serialize")]
    pub confidence: Decimal,
    #[default]
    pub group_size: u32,
    pub sample_descriptions: Option<serde_json::Value>,
    #[default]
    pub status: RuleSuggestionStatus,
    #[serde(serialize_with = "model_date::serialize")]
    pub created_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub updated_at: Option<Timestamp>,

    #[belongs_to(foreign_key = "suggestion_run_id")]
    pub run: BelongsTo<SuggestionRun>,
    #[belongs_to(foreign_key = "proposed_category_id", filter = Category::not_deleted())]
    pub proposed_category: BelongsTo<Option<Category>>,
}

impl RuleSuggestion {
    /// The confidence as PHP's `float` cast reads it.
    #[must_use]
    pub fn confidence_f64(&self) -> f64 {
        self.confidence.to_f64().unwrap_or_default()
    }

    /// Whether it proposes creating a brand-new category.
    #[must_use]
    pub const fn proposes_new_category(&self) -> bool {
        self.proposed_category_id.is_none() && self.new_category_name.is_some()
    }

    /// A stable key for the category it targets, so suggestions heading to the same category can
    /// be grouped into a single OR rule.
    #[must_use]
    pub fn category_group_key(&self) -> String {
        if let Some(category_id) = self.proposed_category_id {
            return format!("cat:{category_id}");
        }

        format!(
            "new:{}:{}",
            self.new_category_direction.as_deref().unwrap_or_default(),
            self.new_category_name
                .as_deref()
                .unwrap_or_default()
                .trim()
                .to_lowercase()
        )
    }
}

/// `Database\Factories\SuggestionRunFactory`.
#[factory(SuggestionRun)]
pub struct SuggestionRunFactory;

impl SuggestionRunFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<SuggestionRun> {
        create!(SuggestionRun {
            user: User::factory(),
            status: SuggestionRunStatus::Completed,
            transactions_considered: fake.number(50..=500_u32),
            suggestions_count: fake.number(1..=15_u32),
        })
    }

    #[must_use]
    pub fn pending(self) -> Self {
        self.state(|run, _| run.status(SuggestionRunStatus::Pending).suggestions_count(0_u32))
    }

    #[must_use]
    pub fn empty(self) -> Self {
        self.state(|run, _| run.status(SuggestionRunStatus::Empty).suggestions_count(0_u32))
    }

    #[must_use]
    pub fn failed(self) -> Self {
        self.state(|run, _| {
            run.status(SuggestionRunStatus::Failed)
                .suggestions_count(0_u32)
                .error("Generation failed.")
        })
    }
}

/// `Database\Factories\RuleSuggestionFactory`.
#[factory(RuleSuggestion)]
pub struct RuleSuggestionFactory;

impl RuleSuggestionFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<RuleSuggestion> {
        let token = fake.unique().company();
        let samples = serde_json::json!([format!("{token} 1234"), format!("{token} 5678")]);

        create!(RuleSuggestion {
            run: SuggestionRun::factory(),
            group_key: token.to_lowercase(),
            match_field: "description",
            match_operator: "contains",
            match_token: token.to_lowercase(),
            confidence: fake_confidence(fake, 0.7),
            group_size: fake.number(3..=30_u32),
            sample_descriptions: samples,
            status: RuleSuggestionStatus::Pending,
        })
    }

    /// A suggestion to create the category `name`, shown in `direction`.
    #[must_use]
    pub fn proposes_new_category(self, name: &str, direction: &str) -> Self {
        let (name, direction) = (name.to_owned(), direction.to_owned());

        self.state(move |suggestion, _| {
            suggestion
                .proposed_category_id(None::<Uuid>)
                .new_category_name(name.clone())
                .new_category_direction(direction.clone())
        })
    }
}
