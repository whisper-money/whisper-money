//! The `labels` table: `App\Models\Label`.

use laravel::model::{BelongsTo, BelongsToMany, Draft, Faker, Hooks, IntoCreate, create, factory, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;

use crate::enums::LabelSource;
use crate::http::middleware::current_language;
use crate::locale::Translations;
use crate::models::category::COLORS;
use crate::models::concerns::{self, Archivable, BelongsToSpace, SoftDeletes};
use crate::models::{AutomationRule, Space, Transaction, User, model_date};

/// A row of `labels`: a tag the user puts on transactions. An archived label stays on the
/// transactions that carry it and keeps working in filters and reports, but can't be assigned anew.
///
/// It serializes without `space_id` and without its join row, so it looks the same loaded on its
/// own or through a transaction or rule.
///
/// The PHP model soft-deletes: a query must add [`SoftDeletes::not_deleted`] itself.
#[model(hooks)]
pub struct Label {
    pub id: Uuid,
    pub user_id: Uuid,
    pub name: String,
    pub color: String,
    #[default]
    pub source: LabelSource,
    #[serde(serialize_with = "model_date::serialize")]
    pub archived_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub created_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub updated_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub deleted_at: Option<Timestamp>,
    #[serde(skip)]
    pub space_id: Option<Uuid>,

    #[belongs_to]
    pub user: BelongsTo<User>,
    #[belongs_to]
    pub space: BelongsTo<Option<Space>>,
    /// Read-only from this side: links are written by [`Transaction::attach_labels`], which gives
    /// them the key and timestamps `label_transaction` needs.
    #[belongs_to_many(filter = Transaction::not_deleted())]
    pub transactions: BelongsToMany<Transaction>,
    /// Read-only from this side: links are written by [`AutomationRule::sync_labels`].
    #[belongs_to_many(table = "automation_rule_labels", filter = AutomationRule::not_deleted())]
    pub automation_rules: BelongsToMany<AutomationRule>,
}

impl Hooks for Label {
    async fn creating(draft: &mut Draft<Self>) -> laravel::Result<()> {
        concerns::fill_default_space(draft).await
    }
}

impl BelongsToSpace for Label {
    const USER_ID: laravel::model::Column<Self, Uuid> = Self::user_id;
    const SPACE_ID: laravel::model::Column<Self, Option<Uuid>> = Self::space_id;
}

impl SoftDeletes for Label {
    const DELETED_AT: laravel::model::Column<Self, Option<Timestamp>> = Self::deleted_at;
}

impl Archivable for Label {
    const ARCHIVED_AT: laravel::model::Column<Self, Option<Timestamp>> = Self::archived_at;
}

impl Label {
    /// Labels the user manages directly: the ones they made and the onboarding's "Estimate" one,
    /// not those backing a savings goal (`scopeUserManaged`).
    #[must_use]
    pub fn user_managed() -> laravel::db::Condition {
        Self::source.is_in([LabelSource::User, LabelSource::Estimate])
    }

    /// The first archived label among `label_ids` that `carried` doesn't hold already: one a write
    /// may not add (`ArchivedLabelGuard::newlyAddedArchived`). A deleted label is never one.
    ///
    /// # Errors
    ///
    /// Fails when the labels can't be read.
    pub async fn first_newly_archived(label_ids: &[Uuid], carried: &[Uuid]) -> laravel::Result<Option<Self>> {
        let added: Vec<Uuid> = label_ids.iter().copied().filter(|id| !carried.contains(id)).collect();
        if added.is_empty() {
            return Ok(None);
        }

        Self::query()
            .filter(Self::id.is_in(added) & Self::archived() & Self::not_deleted())
            .first()
            .await
    }

    /// Why this archived label can't be added (`ArchivedLabelGuard::message`), in the request's
    /// language.
    #[must_use]
    pub fn archived_message(&self) -> String {
        Translations::of(&current_language())
            .get("The label “:name” is archived, so it cannot be added. Unarchive it first to use it again.")
            .replace(":name", &self.name)
    }
}

// @parity policy:App\Policies\LabelPolicy
concerns::handles_user_ownership!(LabelPolicy for Label);

/// `Database\Factories\LabelFactory`.
#[factory(Label)]
pub struct LabelFactory;

impl LabelFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<Label> {
        create!(Label {
            name: fake.unique().word(),
            color: *fake.pick(&COLORS),
            user: User::factory(),
        })
    }

    /// The label the onboarding quick-expenses step puts on the round monthly figures it stores.
    #[must_use]
    pub fn estimate(self) -> Self {
        self.state(|label, _| label.name("Estimate").color("amber").source(LabelSource::Estimate))
    }

    #[must_use]
    pub fn archived(self) -> Self {
        self.state(|label, _| label.archived_at(laravel::now().timestamp()))
    }
}
