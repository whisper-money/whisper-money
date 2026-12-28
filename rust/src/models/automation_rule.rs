//! The `automation_rules` table: `App\Models\AutomationRule`, and its `automation_rule_labels`
//! pivot (`App\Models\AutomationRuleLabel`), written through [`AutomationRule::sync_labels`].

use laravel::db;
use laravel::model::{
    BelongsTo, BelongsToMany, Changes, Draft, Faker, Hooks, IntoCreate, create, factory, model, update,
};
use laravel::str::Uuid;
use laravel::time::Timestamp;

use crate::enums::RuleOrigin;
use crate::models::concerns::{self, Archivable, BelongsToSpace, SoftDeletes};
use crate::models::{Category, Label, Space, User, model_date};

/// A row of `automation_rules`: a JsonLogic condition (`rules_json`) and what to do to the
/// transactions it matches (a category, a note, labels).
///
/// It serializes without `space_id`, then the loaded relations. The PHP model soft-deletes: a query
/// must add [`SoftDeletes::not_deleted`] itself.
#[model(hooks)]
pub struct AutomationRule {
    pub id: Uuid,
    pub user_id: Uuid,
    pub title: String,
    #[default]
    pub priority: i32,
    #[default]
    pub origin: RuleOrigin,
    pub rules_json: serde_json::Value,
    pub action_category_id: Option<Uuid>,
    pub action_note: Option<String>,
    #[serde(serialize_with = "model_date::serialize")]
    pub deleted_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub created_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub updated_at: Option<Timestamp>,
    #[serde(skip)]
    pub space_id: Option<Uuid>,

    #[belongs_to]
    pub user: BelongsTo<User>,
    #[belongs_to]
    pub space: BelongsTo<Option<Space>>,
    #[belongs_to(foreign_key = "action_category_id", filter = Category::not_deleted())]
    pub category: BelongsTo<Option<Category>>,
    #[belongs_to_many(table = "automation_rule_labels", filter = Label::not_deleted())]
    pub labels: BelongsToMany<Label>,
}

impl Hooks for AutomationRule {
    async fn creating(draft: &mut Draft<Self>) -> laravel::Result<()> {
        if let Some(title) = draft.get(Self::title) {
            let title = Self::fitting_title(title);
            draft.set(Self::title, title);
        }

        concerns::fill_default_space(draft).await
    }

    async fn updating(&mut self, changes: &Changes<Self>) -> laravel::Result<()> {
        if changes.has(Self::title) {
            self.title = Self::fitting_title(&self.title);
        }

        Ok(())
    }
}

impl BelongsToSpace for AutomationRule {
    const USER_ID: laravel::model::Column<Self, Uuid> = Self::user_id;
    const SPACE_ID: laravel::model::Column<Self, Option<Uuid>> = Self::space_id;
}

impl SoftDeletes for AutomationRule {
    const DELETED_AT: laravel::model::Column<Self, Option<Timestamp>> = Self::deleted_at;
}

impl AutomationRule {
    pub const MAX_TITLE_LENGTH: usize = 255;

    /// The title cut to the column, as `setTitleAttribute` does: generated titles are built from
    /// bank merchant names and AI tokens nothing bounds, and must never abort the write. A user's
    /// own title never gets here too long, the form request rejects it first.
    fn fitting_title(title: &str) -> String {
        title.chars().take(Self::MAX_TITLE_LENGTH).collect()
    }

    /// Rules of one origin (`scopeOrigin`).
    #[must_use]
    pub fn of_origin(origin: RuleOrigin) -> db::Condition {
        Self::origin.eq(origin)
    }

    /// The ids of the labels the rule applies, archived ones included.
    ///
    /// # Errors
    ///
    /// Fails when the labels can't be read.
    pub async fn label_ids(&self) -> laravel::Result<Vec<Uuid>> {
        Ok(self.labels().get().await?.into_iter().map(|label| label.id).collect())
    }

    /// The labels applying the rule adds: its labels minus the archived ones, which it skips while
    /// still applying its other actions. Reads the loaded `labels` when there are.
    ///
    /// # Errors
    ///
    /// Fails when the labels can't be read.
    pub async fn assignable_label_ids(&self) -> laravel::Result<Vec<Uuid>> {
        let labels = match self.labels.try_loaded() {
            Some(labels) => labels.to_vec(),
            None => self.labels().get().await?,
        };

        Ok(labels
            .into_iter()
            .filter(|label| !label.is_archived())
            .map(|label| label.id)
            .collect())
    }

    /// Makes `label_ids` the rule's labels. Attaching or detaching one is an edit of the rule, so
    /// it moves the rule's `updated_at` (`AutomationRuleLabel::$touches`), which tells the client
    /// its list is stale. Links are keyed by a UUID the database doesn't generate, so new ones get
    /// one here.
    ///
    /// # Errors
    ///
    /// Fails when the links or the rule can't be written.
    pub async fn sync_labels(&mut self, label_ids: &[Uuid]) -> laravel::Result<()> {
        // The pivot itself, as Eloquent's `sync` reads it: links to deleted labels count too.
        let links = || db::table("automation_rule_labels").filter(db::col("automation_rule_id").eq(self.id));
        let current: Vec<Uuid> = links().pluck("label_id").await?;
        let detached: Vec<Uuid> = current.iter().copied().filter(|id| !label_ids.contains(id)).collect();
        let attached: Vec<_> = label_ids
            .iter()
            .copied()
            .filter(|id| !current.contains(id))
            .map(|id| (id, db::values! { id: laravel::str::uuid7() }))
            .collect();

        if detached.is_empty() && attached.is_empty() {
            return Ok(());
        }
        if !detached.is_empty() {
            links().filter(db::col("label_id").is_in(detached)).delete().await?;
        }
        if !attached.is_empty() {
            self.labels().attach(attached).await?;
        }

        update!(self {
            updated_at: laravel::now().timestamp()
        })
        .await
    }
}

// @parity policy:App\Policies\AutomationRulePolicy
concerns::handles_user_ownership!(AutomationRulePolicy for AutomationRule);

/// `Database\Factories\AutomationRuleFactory`. The PHP factory leaves the owner to each test; here
/// it makes one, as every create needs it.
#[factory(AutomationRule)]
pub struct AutomationRuleFactory;

impl AutomationRuleFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<AutomationRule> {
        create!(AutomationRule {
            user: User::factory(),
            title: fake.sentence(),
            priority: fake.number(0..=100_i32),
            rules_json: serde_json::json!({
                "and": [
                    { ">": [{ "var": "amount" }, 100] },
                    { "in": ["grocery", { "var": "description" }] },
                ],
            }),
            origin: RuleOrigin::User,
        })
    }

    /// A rule created and maintained by AI auto-categorization.
    #[must_use]
    pub fn ai(self) -> Self {
        self.state(|rule, _| rule.origin(RuleOrigin::Ai))
    }

    /// A rule learned from a user's category correction.
    #[must_use]
    pub fn correction(self) -> Self {
        self.state(|rule, _| rule.origin(RuleOrigin::Correction))
    }
}
