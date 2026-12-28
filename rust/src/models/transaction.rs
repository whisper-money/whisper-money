//! The `transactions` table: `App\Models\Transaction`, and its `label_transaction` pivot
//! (`App\Models\LabelTransaction`), written through [`Transaction::attach_labels`].
//!
//! The `TransactionCreated`, `TransactionUpdated` and `TransactionDeleted` events the PHP model
//! dispatches are in [`crate::events`]: Rust has no model hook after a write, so the code that writes
//! a transaction dispatches them.
//!
//! Left to the tasks that port what it needs (TODO):
//! - `scopeJoinOwningAccount`, `scopeWithoutArchivedAccountActivity`, `scopeCountingTowardsTotals`,
//!   `scopeSetAsideInto` and `ownedAmount`, which join `accounts`: they come with the cashflow and
//!   budget tasks that query through them (`scopeApplyFilters` is
//!   `services::transaction_filters`, and the cashflow block filter joins `accounts` there).

use laravel::db::{self, Condition};
use laravel::model::{
    BelongsTo, BelongsToMany, Changes, Draft, Faker, Fill, HasMany, Hooks, IntoCreate, ModelList, Relation, create,
    factory, model,
};
use laravel::numeric::Decimal;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use laravel::time::civil::Date;
use laravel::validation::Sometimes;

use crate::enums::{AccountType, CategorySource, CategoryType, LabelSource, RuleOrigin, TransactionSource};
use crate::models::concerns::{self, BelongsToSpace, SoftDeletes};
use crate::models::{
    Account, AutomationRule, BudgetTransaction, Category, Label, Space, User, decimal_number, model_date,
};
use crate::support::ownership_share::OwnershipShare;

/// How many rows [`Transaction::load_labels`] reads the labels of at once.
const LABELS_BATCH: usize = 200;

/// A row of `transactions`: one movement of money on an account.
///
/// It serializes as the PHP model's `toArray()` does: the hidden columns (`space_id`,
/// `original_description`, `external_transaction_id`, `dedup_fingerprint`, `raw_data`,
/// `categorized_by_rule_id`, `ai_model`, `deleted_at`, `import_id`) left out, the dates as `Y-m-d`,
/// then the loaded relations.
///
/// The PHP model soft-deletes: a query must add [`SoftDeletes::not_deleted`] itself. A split
/// original is soft-deleted, so `split_parent` reads it trashed or not, as PHP's `withTrashed()`
/// callers do.
#[model(hooks)]
pub struct Transaction {
    pub id: Uuid,
    pub user_id: Uuid,
    pub account_id: Uuid,
    pub split_parent_id: Option<Uuid>,
    pub category_id: Option<Uuid>,
    pub category_source: Option<CategorySource>,
    #[serde(serialize_with = "decimal_number::serialize_option")]
    pub ai_confidence: Option<Decimal>,
    #[serde(skip)]
    pub categorized_by_rule_id: Option<Uuid>,
    pub ai_suggested_category_id: Option<Uuid>,
    #[serde(serialize_with = "model_date::serialize")]
    pub ai_suggested_category_at: Option<Timestamp>,
    #[serde(skip)]
    pub ai_model: Option<String>,
    pub description: String,
    /// The description as it arrived, kept as it was when a bank or imported row is renamed.
    pub source_description: Option<String>,
    #[serde(skip)]
    pub original_description: Option<String>,
    pub transaction_date: Date,
    pub source_date: Option<Date>,
    pub amount: i64,
    /// The user's share of this row, in percent, over its account's; `None` inherits the account's.
    #[serde(serialize_with = "decimal_number::serialize_share")]
    pub ownership_percentage: Option<Decimal>,
    pub currency_code: String,
    pub notes: Option<String>,
    #[default]
    pub source: TransactionSource,
    #[serde(skip)]
    pub external_transaction_id: Option<String>,
    #[serde(skip)]
    pub dedup_fingerprint: Option<String>,
    #[serde(skip)]
    pub raw_data: Option<serde_json::Value>,
    pub creditor_name: Option<String>,
    pub debtor_name: Option<String>,
    #[serde(serialize_with = "model_date::serialize")]
    pub created_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub updated_at: Option<Timestamp>,
    #[serde(skip)]
    pub deleted_at: Option<Timestamp>,
    #[serde(skip)]
    pub space_id: Option<Uuid>,
    #[serde(skip)]
    pub import_id: Option<Uuid>,

    #[belongs_to]
    pub user: BelongsTo<User>,
    /// The account, deleted or not: unlike PHP's soft-delete scope, which reads a deleted
    /// account as missing, a required relation always has its row.
    #[belongs_to]
    pub account: BelongsTo<Account>,
    #[belongs_to]
    pub space: BelongsTo<Option<Space>>,
    #[belongs_to(foreign_key = "split_parent_id")]
    pub split_parent: BelongsTo<Option<Transaction>>,
    /// The parts this transaction was split into: empty unless it is a split original.
    #[has_many(foreign_key = "split_parent_id", filter = Transaction::not_deleted())]
    pub splits: HasMany<Transaction>,
    /// Every part of the same split, this one included, keyed on the shared parent.
    #[has_many(foreign_key = "split_parent_id", local_key = "split_parent_id", filter = Transaction::not_deleted())]
    pub split_siblings: HasMany<Transaction>,
    #[belongs_to(filter = Category::not_deleted())]
    pub category: BelongsTo<Option<Category>>,
    #[belongs_to(foreign_key = "categorized_by_rule_id", filter = AutomationRule::not_deleted())]
    pub categorized_by_rule: BelongsTo<Option<AutomationRule>>,
    #[belongs_to(foreign_key = "ai_suggested_category_id", filter = Category::not_deleted())]
    pub suggested_category: BelongsTo<Option<Category>>,
    #[belongs_to_many(filter = Label::not_deleted())]
    pub labels: BelongsToMany<Label>,
    /// `labels` with the deleted ones too: a row stays an estimate after its label is deleted.
    #[belongs_to_many(table = "label_transaction")]
    pub labels_with_trashed: BelongsToMany<Label>,
    #[has_many]
    pub budget_transactions: HasMany<BudgetTransaction>,
}

/// The category a user or a rule gives a transaction, with who chose it: columns that change
/// together, so `fill` a create or an update with it instead of setting them one by one.
#[derive(Fill)]
#[fills(Transaction)]
pub struct CategoryProvenance {
    category_id: Option<Uuid>,
    category_source: Option<CategorySource>,
    ai_confidence: Sometimes<Option<Decimal>>,
    categorized_by_rule_id: Option<Uuid>,
}

impl CategoryProvenance {
    /// The user's own choice, which forgets how the category was guessed; `None` leaves the
    /// transaction uncategorized, chosen by nobody.
    #[must_use]
    pub fn by_hand(category_id: Option<Uuid>) -> Self {
        Self {
            category_id,
            category_source: category_id.map(|_| CategorySource::Manual),
            ai_confidence: Sometimes::Present(None),
            categorized_by_rule_id: None,
        }
    }

    /// The category an automation rule files the transaction in. The confidence of an earlier AI
    /// guess stays, as it always has.
    #[must_use]
    pub const fn by_rule(rule_id: Uuid, category_id: Uuid) -> Self {
        Self {
            category_id: Some(category_id),
            category_source: Some(CategorySource::Rule),
            ai_confidence: Sometimes::Missing,
            categorized_by_rule_id: Some(rule_id),
        }
    }
}

impl Hooks for Transaction {
    /// A transaction lives in its account's space (the account is the tenant anchor), so bank-sync
    /// inserts land in the right space whichever space the syncing user is viewing; the owner's
    /// current space otherwise.
    ///
    /// It also keeps the description it arrives with, unless the writer sets its own.
    // @parity observer:App\Models\Transaction::creating
    async fn creating(draft: &mut Draft<Self>) -> laravel::Result<()> {
        if draft.get(Self::source_description).is_none_or(Option::is_none) {
            let description = draft.get(Self::description).cloned();
            draft.set(Self::source_description, description);
        }

        if draft.get(Self::space_id).is_none_or(Option::is_none)
            && let Some(&account_id) = draft.get(Self::account_id)
        {
            let space_id = Account::query()
                .filter(Account::id.eq(account_id) & Account::not_deleted())
                .value(Account::space_id)
                .await?
                .flatten();
            if space_id.is_some() {
                draft.set(Self::space_id, space_id);
                return Ok(());
            }
        }

        concerns::fill_default_space(draft).await
    }

    /// Keeps the date the source gave a row once the user moves it onto another day, so the sync
    /// watermark and the derived balance history stay on the source's timeline. Only the first move
    /// records it; manual rows have no source timeline and keep it empty.
    ///
    /// A manual row has no source text of its own either: renaming it renames its source.
    // @parity observer:App\Models\Transaction::updating
    // @parity observer:App\Models\Transaction::updating#2
    async fn updating(&mut self, changes: &Changes<Self>) -> laravel::Result<()> {
        if self.source == TransactionSource::ManuallyCreated && changes.has(Self::description) {
            self.source_description = Some(self.description.clone());
        }
        if self.source == TransactionSource::ManuallyCreated
            || self.source_date.is_some()
            || !changes.has(Self::transaction_date)
        {
            return Ok(());
        }

        self.source_date = Some(*changes.old(Self::transaction_date));

        Ok(())
    }
}

impl BelongsToSpace for Transaction {
    const USER_ID: laravel::model::Column<Self, Uuid> = Self::user_id;
    const SPACE_ID: laravel::model::Column<Self, Option<Uuid>> = Self::space_id;
}

impl SoftDeletes for Transaction {
    const DELETED_AT: laravel::model::Column<Self, Option<Timestamp>> = Self::deleted_at;
}

impl Transaction {
    /// Whether this row is one part of a split rather than a transaction the account produced.
    #[must_use]
    pub const fn is_split_part(&self) -> bool {
        self.split_parent_id.is_some()
    }

    /// The description as it arrived, or the current one for a row the backfill of
    /// `source_description` hasn't reached (`sourceDescriptionOrDescription`).
    #[must_use]
    pub fn source_text(&self) -> &str {
        self.source_description.as_deref().unwrap_or(&self.description)
    }

    /// Whether the user renamed the row away from the text it arrived with.
    #[must_use]
    pub fn is_description_edited(&self) -> bool {
        self.source_text() != self.description
    }

    /// The type of the loaded category: `None` when it is unloaded or there is none.
    #[must_use]
    pub fn category_type(&self) -> Option<CategoryType> {
        self.category.try_loaded()?.as_ref().map(|category| category.r#type)
    }

    /// Whether it sits on the income side of a cashflow split: booked to an income category (a
    /// reversal there nets back out) or an uncategorized inflow. Reads the loaded `category`.
    #[must_use]
    pub fn is_income_side(&self) -> bool {
        self.category_type() == Some(CategoryType::Income) || (self.category_id.is_none() && self.amount > 0)
    }

    /// Whether it sits on the expense side: booked to an expense category (a refund there nets back
    /// out) or an uncategorized outflow. Reads the loaded `category`.
    #[must_use]
    pub fn is_expense_side(&self) -> bool {
        self.category_type() == Some(CategoryType::Expense) || (self.category_id.is_none() && self.amount < 0)
    }

    /// Whether it is a savings or investment row booked on a savings, investment or retirement
    /// account: the leg on the other account already counts that money. Reads the loaded
    /// `category` and `account`.
    #[must_use]
    pub fn is_set_aside_account_leg(&self) -> bool {
        let account_type = self
            .account
            .try_loaded()
            .filter(|account| !account.is_deleted())
            .map(|account| account.r#type);

        self.category_type().is_some_and(CategoryType::is_set_aside)
            && account_type.is_some_and(AccountType::is_set_aside)
    }

    /// Whether AI assigned the category, directly or through an AI-made rule. The rule's origin
    /// counts only when `categorized_by_rule` is loaded, so this never queries.
    #[must_use]
    pub fn ai_categorized(&self) -> bool {
        self.category_source == Some(CategorySource::Ai)
            || self
                .categorized_by_rule
                .try_loaded()
                .and_then(Option::as_ref)
                .is_some_and(|rule| rule.origin == RuleOrigin::Ai)
    }

    /// The user's share of this transaction: its own when set, otherwise the loaded
    /// account's, otherwise (none loaded, or deleted) all of it.
    #[must_use]
    pub fn ownership_share(&self) -> OwnershipShare {
        let account = self.account.try_loaded().filter(|account| !account.is_deleted());

        OwnershipShare::effective(
            self.ownership_percentage.as_ref(),
            account.map(|account| account.ownership_percentage),
        )
    }

    /// The owner's share of an amount this transaction holds. Balances never read this: they stay
    /// on the account's share ([`Account::share_of_amount`]).
    #[must_use]
    pub fn owner_share_of(&self, amount: i64) -> i64 {
        self.ownership_share().of(amount)
    }

    /// The ids of the labels it carries, from the loaded relation when there is one.
    ///
    /// # Errors
    ///
    /// Fails when the labels can't be read.
    pub async fn label_ids(&self) -> laravel::Result<Vec<Uuid>> {
        if let Some(labels) = self.labels.try_loaded() {
            return Ok(labels.iter().map(|label| label.id).collect());
        }

        Ok(self.labels().get().await?.into_iter().map(|label| label.id).collect())
    }

    /// Links labels to the transaction. `label_transaction` keys its rows by a UUID the database
    /// doesn't generate and stamps them (`LabelTransaction`, `withTimestamps`), so links are written
    /// here rather than by a bare `attach`.
    ///
    /// # Errors
    ///
    /// Fails when a link can't be written, such as one that already exists.
    pub async fn attach_labels(&self, label_ids: impl IntoIterator<Item = Uuid>) -> laravel::Result<()> {
        let now = laravel::now().timestamp();
        let label_ids: Vec<Uuid> = label_ids.into_iter().collect();
        // Rising ids, as PHP's monotonic `uuid7` gives them inserted one by one: the labels read
        // back without an order follow the links' ids.
        let mut ids: Vec<Uuid> = label_ids.iter().map(|_| laravel::str::uuid7()).collect();
        ids.sort();
        let links: Vec<_> = label_ids
            .into_iter()
            .zip(ids)
            .map(|(label_id, id)| (label_id, db::values! { id: id, created_at: now, updated_at: now }))
            .collect();
        if links.is_empty() {
            return Ok(());
        }

        self.labels().attach(links).await?;

        Ok(())
    }

    /// Makes `label_ids` the transaction's only labels (`labels()->sync()`): links every one it
    /// lacks and drops every other link, a deleted label's included, as PHP's pivot query reads
    /// the join table alone.
    ///
    /// # Errors
    ///
    /// Fails when the links can't be read or written.
    pub async fn sync_labels(&self, label_ids: impl IntoIterator<Item = Uuid>) -> laravel::Result<()> {
        let mut wanted: Vec<Uuid> = Vec::new();
        for id in label_ids {
            if !wanted.contains(&id) {
                wanted.push(id);
            }
        }
        let current: Vec<Uuid> = self
            .labels_with_trashed()
            .get()
            .await?
            .into_iter()
            .map(|label| label.id)
            .collect();

        let dropped: Vec<Uuid> = current.iter().copied().filter(|id| !wanted.contains(id)).collect();
        if !dropped.is_empty() {
            self.labels_with_trashed().detach(dropped).await?;
        }

        self.attach_labels(wanted.into_iter().filter(|id| !current.contains(id)))
            .await
    }

    /// Loads the other parts of a split onto whichever of these rows are parts, in one query. Not an
    /// eager load on the query: that would run even when no row is a part, which is every page of
    /// every user who has never split anything.
    ///
    /// PHP selects only `id`, `split_parent_id`, `category_id` and `amount` of each sibling
    /// (`SPLIT_SIBLING_COLUMNS`); here they are whole rows, a superset of what the table reads.
    ///
    /// # Errors
    ///
    /// Fails when the siblings can't be read.
    pub async fn load_split_siblings(transactions: &mut Vec<Self>) -> laravel::Result<()> {
        if !transactions.iter().any(Self::is_split_part) {
            return Ok(());
        }

        let (mut parts, rest): (Vec<_>, Vec<_>) = std::mem::take(transactions)
            .into_iter()
            .enumerate()
            .partition(|(_, row)| row.is_split_part());
        let (positions, mut rows): (Vec<usize>, Vec<Self>) = parts.drain(..).unzip();
        let loaded = rows.load(Self::split_siblings).await;

        let mut merged: Vec<(usize, Self)> = positions.into_iter().zip(rows).chain(rest).collect();
        merged.sort_by_key(|(position, _)| *position);
        *transactions = merged.into_iter().map(|(_, row)| row).collect();

        loaded
    }

    /// Loads `labels` for a list with no limit on its rows, in batches: past a few hundred ids MySQL
    /// starts from every user's labels instead of from these rows, and reads the whole pivot table.
    ///
    /// # Errors
    ///
    /// Fails when the labels can't be read.
    pub async fn load_labels(transactions: &mut [Self]) -> laravel::Result<()> {
        for batch in transactions.chunks_mut(LABELS_BATCH) {
            batch.load(Self::labels).await?;
        }

        Ok(())
    }

    /// Rows the AI backfill can act on: still uncategorized (`scopePendingAiCategorization`).
    #[must_use]
    pub fn pending_ai_categorization() -> Condition {
        Self::category_id.is_null()
    }

    /// `scopeExpenseSide`, the SQL twin of [`Transaction::is_expense_side`].
    #[must_use]
    pub fn expense_side() -> Condition {
        Self::category.exists_where(Category::r#type.eq(CategoryType::Expense))
            | (Self::category_id.is_null() & Self::amount.lt(0))
    }

    /// `scopeWithoutArchivedAccountActivity`, over a joined `accounts`: a row dated on or after the
    /// day its account was archived no longer counts.
    #[must_use]
    pub fn without_archived_account_activity() -> Condition {
        laravel::db::col("accounts.archived_at").is_null()
            | laravel::db::raw!("transactions.transaction_date < date(accounts.archived_at)")
    }

    /// Rows the user typed in as round monthly figures during onboarding: they carry the "Estimate"
    /// label, deleted or not (`scopeEstimates`).
    #[must_use]
    pub fn estimates() -> Condition {
        Self::labels_with_trashed.exists_where(Label::source.eq(LabelSource::Estimate))
    }

    /// Everything but [`Transaction::estimates`] (`scopeWithoutEstimates`).
    #[must_use]
    pub fn without_estimates() -> Condition {
        !Self::estimates()
    }

    /// An inclusive `transaction_date` range, either end optional (`scopeTransactionDateWithin`).
    /// PHP also takes unparseable string bounds, which match nothing; callers here parse first.
    #[must_use]
    pub fn transaction_date_within(from: Option<Date>, to: Option<Date>) -> Condition {
        db::all(
            from.map(|from| Self::transaction_date.ge(from))
                .into_iter()
                .chain(to.map(|to| Self::transaction_date.le(to))),
        )
    }
}

// @parity policy:App\Policies\TransactionPolicy
concerns::handles_user_ownership!(TransactionPolicy for Transaction);

/// `Database\Factories\TransactionFactory`.
#[factory(Transaction)]
pub struct TransactionFactory;

const CURRENCIES: [&str; 4] = ["USD", "EUR", "GBP", "CHF"];

impl TransactionFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<Transaction> {
        let today = laravel::now().date();
        let a_year_ago = today.saturating_sub(laravel::time::ToSpan::years(1));
        let notes = fake.boolean(50).then(|| fake.paragraph());

        create!(Transaction {
            user: User::factory(),
            account: Account::factory(),
            category: Category::factory(),
            description: fake.sentence(),
            transaction_date: fake.date_between(a_year_ago, today),
            amount: fake.number(-100_000..=100_000_i64),
            currency_code: *fake.pick(&CURRENCIES),
            notes,
            source: TransactionSource::ManuallyCreated,
        })
    }

    #[must_use]
    pub fn imported(self) -> Self {
        self.state(|transaction, _| transaction.source(TransactionSource::Imported))
    }

    #[must_use]
    pub fn enable_banking(self) -> Self {
        self.state(|transaction, fake| {
            transaction
                .source(TransactionSource::EnableBanking)
                .external_transaction_id(fake.uuid().to_string())
        })
    }
}
