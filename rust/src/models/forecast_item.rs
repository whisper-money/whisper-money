//! The `forecast_items` table: `App\Models\ForecastItem`.

use laravel::db::Condition;
use laravel::model::{BelongsTo, Draft, Eager, Faker, HasMany, Hooks, IntoCreate, Relation, create, factory, model};
use laravel::str::Uuid;
use laravel::time::civil::Date;
use laravel::time::{Timestamp, ToSpan};

use crate::enums::{ForecastConfidence, ForecastFrequency, ForecastItemKind, ForecastItemSource};
use crate::models::concerns::{self, Archivable, BelongsToSpace, SoftDeletes};
use crate::models::{
    Account, Category, ForecastItemOverride, ForecastItemVersion, ForecastMatch, User, array_json, model_date,
};

/// A row of `forecast_items`: an expected movement on an account, once or on a schedule, with its
/// amount in [`ForecastItemVersion`]s. Serializes without `space_id`.
///
/// The PHP model soft-deletes: a query must add [`SoftDeletes::not_deleted`] itself.
#[model(hooks)]
pub struct ForecastItem {
    pub id: Uuid,
    pub user_id: Uuid,
    #[serde(skip)]
    pub space_id: Option<Uuid>,
    pub account_id: Uuid,
    pub destination_account_id: Option<Uuid>,
    #[default]
    pub destination_external: bool,
    pub category_id: Option<Uuid>,
    pub name: String,
    pub kind: ForecastItemKind,
    pub frequency: ForecastFrequency,
    pub anchor_date: Date,
    pub ends_on: Option<Date>,
    pub source: ForecastItemSource,
    pub confidence: ForecastConfidence,
    #[serde(serialize_with = "array_json::serialize_option")]
    pub match_rules_json: Option<serde_json::Value>,
    #[default]
    pub date_window_days: u16,
    #[default]
    pub amount_tolerance: i64,
    pub fingerprint: Option<String>,
    #[serde(serialize_with = "model_date::serialize")]
    pub archived_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub created_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub updated_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub deleted_at: Option<Timestamp>,

    #[belongs_to]
    pub user: BelongsTo<User>,
    /// The account, deleted or not, as a required relation always has its row.
    #[belongs_to]
    pub account: BelongsTo<Account>,
    #[belongs_to(foreign_key = "destination_account_id", filter = Account::not_deleted())]
    pub destination_account: BelongsTo<Option<Account>>,
    #[belongs_to(filter = Category::not_deleted())]
    pub category: BelongsTo<Option<Category>>,
    /// Unordered: PHP's relation sorts by `effective_from`, which a relation here can't declare.
    /// Read it through [`ForecastItem::versions_in_order`] or eager load
    /// [`ForecastItem::versions_by_date`], never bare.
    #[has_many]
    pub versions: HasMany<ForecastItemVersion>,
    #[has_many]
    pub overrides: HasMany<ForecastItemOverride>,
    #[has_many]
    pub matches: HasMany<ForecastMatch>,
}

impl Hooks for ForecastItem {
    async fn creating(draft: &mut Draft<Self>) -> laravel::Result<()> {
        concerns::fill_default_space(draft).await
    }
}

impl BelongsToSpace for ForecastItem {
    const USER_ID: laravel::model::Column<Self, Uuid> = Self::user_id;
    const SPACE_ID: laravel::model::Column<Self, Option<Uuid>> = Self::space_id;
}

impl SoftDeletes for ForecastItem {
    const DELETED_AT: laravel::model::Column<Self, Option<Timestamp>> = Self::deleted_at;
}

impl Archivable for ForecastItem {
    const ARCHIVED_AT: laravel::model::Column<Self, Option<Timestamp>> = Self::archived_at;
}

impl ForecastItem {
    /// Whether the user has a live forecast line in the space: not deleted, not archived.
    ///
    /// # Errors
    ///
    /// Fails when the lines can't be read.
    pub async fn any_live(user_id: Uuid, space_id: Uuid) -> laravel::Result<bool> {
        Self::query()
            .filter(Self::user_id.eq(user_id) & Self::for_space(space_id) & Self::not_deleted() & Self::not_archived())
            .exists()
            .await
    }

    /// Lines the projection draws: not archived, and not merely detected (`scopeProjecting`).
    #[must_use]
    pub fn projecting() -> Condition {
        Self::not_archived() & Self::source.ne(ForecastItemSource::Detected)
    }

    /// The amount history, earliest first, as PHP's `versions` relation orders it.
    ///
    /// # Errors
    ///
    /// Fails when the versions can't be read.
    pub async fn versions_in_order(&self) -> laravel::Result<Vec<ForecastItemVersion>> {
        self.versions()
            .order_by(ForecastItemVersion::effective_from)
            .get()
            .await
    }

    /// The `versions` eager load in PHP's order, earliest first: `.with(ForecastItem::versions_by_date())`.
    pub fn versions_by_date() -> Eager<Self, ForecastItemVersion> {
        Self::versions.query(|versions| versions.order_by(ForecastItemVersion::effective_from))
    }

    /// Whether the line matches any of several payments (an `or` rule) rather than one.
    #[must_use]
    pub fn takes_several_payments(&self) -> bool {
        self.match_rules_json
            .as_ref()
            .and_then(serde_json::Value::as_object)
            .is_some_and(|rules| rules.contains_key("or"))
    }

    /// Whether the line moves money to another account, the user's or someone else's.
    #[must_use]
    pub const fn is_transfer(&self) -> bool {
        self.destination_account_id.is_some() || self.destination_external
    }
}

// @parity policy:App\Policies\ForecastItemPolicy
concerns::handles_forecast_ownership!(ForecastItemPolicy for ForecastItem, owner: |row| Some(row.user_id));

/// `Database\Factories\ForecastItemFactory`: a manual monthly line anchored in the last six months.
/// Pass the owner with `.recycle(&user)` so the account is theirs too.
#[factory(ForecastItem)]
pub struct ForecastItemFactory;

impl ForecastItemFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<ForecastItem> {
        let today = laravel::now().date();

        create!(ForecastItem {
            user: User::factory(),
            account: Account::factory(),
            name: fake.words(2),
            kind: ForecastItemKind::Recurring,
            frequency: ForecastFrequency::Monthly,
            anchor_date: fake.date_between(today.saturating_sub(6.months()), today),
            source: ForecastItemSource::Manual,
            confidence: ForecastConfidence::High,
        })
    }

    #[must_use]
    pub fn frequency(self, frequency: ForecastFrequency) -> Self {
        let kind = if frequency == ForecastFrequency::Once {
            ForecastItemKind::OneOff
        } else {
            ForecastItemKind::Recurring
        };

        self.state(move |item, _| item.frequency(frequency).kind(kind))
    }

    /// A transfer to another account: `destination`, or a new one of the item's owner (pass the
    /// owner with `.recycle(&user)`).
    #[must_use]
    pub fn transfer(self, destination: Option<&Account>) -> Self {
        match destination {
            Some(destination) => {
                let destination_id = destination.id;
                self.state(move |item, _| item.destination_account_id(Some(destination_id)))
            }
            None => self.state(|item, _| item.destination_account(Account::factory())),
        }
    }

    #[must_use]
    pub fn suggested(self) -> Self {
        self.state(|item, _| {
            item.source(ForecastItemSource::Suggested)
                .confidence(ForecastConfidence::Review)
        })
    }

    #[must_use]
    pub fn detected(self) -> Self {
        self.state(|item, _| item.source(ForecastItemSource::Detected))
    }

    #[must_use]
    pub fn archived(self) -> Self {
        self.state(|item, _| item.archived_at(laravel::now().timestamp()))
    }

    /// Gives the line an amount from its anchor date on: one [`ForecastItemVersion`].
    #[must_use]
    pub fn amount(self, amount: i64) -> Self {
        self.after_creating(move |item| async move {
            create!(ForecastItemVersion {
                forecast_item_id: item.id,
                effective_from: item.anchor_date,
                amount,
            })
            .await?;

            Ok(())
        })
    }
}
