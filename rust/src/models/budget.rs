//! The `budgets` table: `App\Models\Budget`, with its `budget_category` and `budget_label` pivots
//! and the `currentPeriods` relation (`App\Models\Relations\CurrentBudgetPeriods`), loaded through
//! [`Budget::load_current_periods`].
//!
//! Left to the budgets task (B9, TODO): the period generation, rollover and transaction assignment
//! of `BudgetPeriodService` and `BudgetTransactionService`, and the jobs and listeners that run
//! them.

use std::collections::BTreeMap;

use laravel::db::{self, Condition};
use laravel::model::{
    BelongsTo, BelongsToMany, Draft, Faker, HasMany, Hooks, IntoCreate, ModelList, Relation, create, factory, model,
};
use laravel::str::Uuid;
use laravel::time::Timestamp;
use laravel::time::civil::Date;

use crate::enums::{BudgetExpenseType, BudgetPeriodType, RolloverType};
use crate::models::concerns::{self, Archivable, BelongsToSpace, SoftDeletes};
use crate::models::{BudgetPeriod, Category, Label, SavingsGoal, Space, User, php_date};

/// A row of `budgets`: a spending limit per period over some categories and labels.
///
/// It serializes as the PHP model's `toArray()` does: without `period_duration`, `space_id` and
/// `user`, which is loaded to read the owner's today, never to be sent.
///
/// The PHP model soft-deletes: a query must add [`SoftDeletes::not_deleted`] itself.
#[model(hooks)]
pub struct Budget {
    pub id: Uuid,
    pub user_id: Uuid,
    pub name: String,
    pub position: Option<u32>,
    pub period_type: BudgetPeriodType,
    #[serde(skip)]
    pub period_duration: Option<i32>,
    pub period_start_day: Option<i32>,
    #[default]
    pub is_catch_all: bool,
    #[serde(serialize_with = "php_date::serialize")]
    pub archived_at: Option<Timestamp>,
    #[default]
    pub rollover_type: RolloverType,
    #[default]
    pub expense_type: BudgetExpenseType,
    #[serde(serialize_with = "php_date::serialize")]
    pub created_at: Option<Timestamp>,
    #[serde(serialize_with = "php_date::serialize")]
    pub updated_at: Option<Timestamp>,
    #[serde(serialize_with = "php_date::serialize")]
    pub deleted_at: Option<Timestamp>,
    #[serde(skip)]
    pub space_id: Option<Uuid>,
    #[default]
    pub notify_on_new_transaction: bool,
    #[default]
    pub notify_on_close_to_limit: bool,
    #[default]
    pub notify_on_over_limit: bool,

    #[belongs_to]
    #[serde(skip)]
    pub user: BelongsTo<User>,
    #[belongs_to]
    pub space: BelongsTo<Option<Space>>,
    #[belongs_to_many(filter = Category::not_deleted())]
    pub categories: BelongsToMany<Category>,
    #[belongs_to_many(filter = Label::not_deleted())]
    pub labels: BelongsToMany<Label>,
    #[has_many]
    pub periods: HasMany<BudgetPeriod>,
    /// The periods covering the owner's today, latest start first. Load it with
    /// [`Budget::load_current_periods`]: "today" depends on each owner, which a plain eager load
    /// can't know, and an existence query or `with_count` on it would match every period.
    #[has_many(foreign_key = "budget_id")]
    pub current_periods: HasMany<BudgetPeriod>,
}

impl Hooks for Budget {
    async fn creating(draft: &mut Draft<Self>) -> laravel::Result<()> {
        concerns::fill_default_space(draft).await
    }
}

impl BelongsToSpace for Budget {
    const USER_ID: laravel::model::Column<Self, Uuid> = Self::user_id;
    const SPACE_ID: laravel::model::Column<Self, Option<Uuid>> = Self::space_id;
}

impl SoftDeletes for Budget {
    const DELETED_AT: laravel::model::Column<Self, Option<Timestamp>> = Self::deleted_at;
}

impl Archivable for Budget {
    const ARCHIVED_AT: laravel::model::Column<Self, Option<Timestamp>> = Self::archived_at;
}

impl Budget {
    /// The largest limit, in minor units, a budget period may have: a savings goal's ceiling.
    pub const MAX_ALLOCATED_AMOUNT: i64 = SavingsGoal::MAX_AMOUNT;

    /// One of the user's budgets: someone else's is a not-found like one that doesn't exist.
    /// Budgets cover the user's whole account rather than a space.
    ///
    /// # Errors
    ///
    /// Fails when there is no such budget of the user's, or it can't be read.
    pub async fn owned_by_or_fail(user: &User, id: Uuid) -> laravel::Result<Self> {
        Self::query()
            .filter(Self::id.eq(id) & Self::user_id.eq(user.id) & Self::not_deleted())
            .first_or_fail()
            .await
    }

    /// The date it is for the budget's owner: the day that decides which period is in progress and
    /// which ones have ended. The app's today (UTC) for an owner that no longer exists. Reads the
    /// loaded `user`, and panics when it isn't loaded.
    #[must_use]
    pub fn owner_today(&self) -> Date {
        owner_today(Some(&*self.user))
    }

    /// The period covering the owner's today, if there is one. Several can cover it (biweekly
    /// chains created before a fix overlap): the latest start is the one the chain continues from.
    /// Loads `user` when it isn't loaded.
    ///
    /// # Errors
    ///
    /// Fails when the owner or the periods can't be read.
    pub async fn current_period(&mut self) -> laravel::Result<Option<BudgetPeriod>> {
        self.load_missing(Self::user).await?;

        self.periods()
            .filter(BudgetPeriod::covering(self.owner_today()))
            .order_by(BudgetPeriod::start_date.desc())
            .first()
            .await
    }

    /// Loads [`Budget::current_periods`] onto every budget in one query, each against its own
    /// owner's today. Owners not loaded already are read in one more query.
    ///
    /// # Errors
    ///
    /// Fails when the owners or the periods can't be read.
    pub async fn load_current_periods(budgets: &mut [Self]) -> laravel::Result<()> {
        if budgets.is_empty() {
            return Ok(());
        }

        let missing_owner_ids: Vec<Uuid> = budgets
            .iter()
            .filter(|budget| !budget.user.is_loaded())
            .map(|budget| budget.user_id)
            .collect();
        let owners = if missing_owner_ids.is_empty() {
            Vec::new()
        } else {
            User::query()
                .filter(User::id.is_in(missing_owner_ids) & User::not_deleted())
                .get()
                .await?
        };

        let mut budget_ids_by_day: BTreeMap<Date, Vec<Uuid>> = BTreeMap::new();
        for budget in budgets.iter() {
            let owner = match budget.user.try_loaded() {
                Some(owner) => Some(owner),
                None => owners.iter().find(|owner| owner.id == budget.user_id),
            };
            budget_ids_by_day.entry(owner_today(owner)).or_default().push(budget.id);
        }

        let covering_each_owners_today = db::any(
            budget_ids_by_day
                .into_iter()
                .map(|(day, ids)| BudgetPeriod::budget_id.is_in(ids) & BudgetPeriod::covering(day)),
        );

        budgets
            .load(Self::current_periods.query(move |periods| {
                periods
                    .filter(covering_each_owners_today.clone())
                    .order_by(BudgetPeriod::start_date.desc())
            }))
            .await
    }

    /// The next period of this budget after `period`: the earliest other one starting on or after
    /// its end date. Inclusive, because not every chain tiles cleanly.
    ///
    /// # Errors
    ///
    /// Fails when the periods can't be read.
    pub async fn period_following(&self, period: &BudgetPeriod) -> laravel::Result<Option<BudgetPeriod>> {
        self.periods()
            .filter(BudgetPeriod::id.ne(period.id) & BudgetPeriod::start_date.ge(period.end_date))
            .order_by(BudgetPeriod::start_date)
            .first()
            .await
    }

    /// Budgets still counting: `scopeNotArchived` with the soft-delete scope.
    #[must_use]
    pub fn active() -> Condition {
        Self::not_deleted() & Self::not_archived()
    }
}

/// The owner's today, or the app's (UTC) without an existing owner.
fn owner_today(owner: Option<&User>) -> Date {
    owner
        .filter(|owner| !owner.is_deleted())
        .map_or_else(|| laravel::now().date(), User::local_today)
}

/// `Database\Factories\BudgetFactory`. Attach categories and labels with
/// `.has(Budget::categories, …)` and `.has(Budget::labels, …)` (PHP's `forCategories` and
/// `forLabels`).
#[factory(Budget)]
pub struct BudgetFactory;

impl BudgetFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<Budget> {
        create!(Budget {
            user: User::factory(),
            name: format!("{} {} Budget", fake.word(), fake.word()),
            period_type: *fake.pick(&BudgetPeriodType::ALL),
            period_start_day: Some(1),
        })
    }

    #[must_use]
    pub fn monthly(self) -> Self {
        self.state(|budget, fake| {
            budget
                .period_type(BudgetPeriodType::Monthly)
                .period_start_day(Some(fake.number(1..=28_i32)))
        })
    }

    #[must_use]
    pub fn weekly(self) -> Self {
        self.state(|budget, fake| {
            budget
                .period_type(BudgetPeriodType::Weekly)
                .period_start_day(Some(fake.number(0..=6_i32)))
        })
    }

    #[must_use]
    pub fn quarterly(self) -> Self {
        self.state(|budget, _| {
            budget
                .period_type(BudgetPeriodType::Quarterly)
                .period_start_day(Some(1))
        })
    }

    #[must_use]
    pub fn yearly(self) -> Self {
        self.state(|budget, _| budget.period_type(BudgetPeriodType::Yearly).period_start_day(Some(1)))
    }

    /// A budget that has stopped counting. Archiving is one-way.
    #[must_use]
    pub fn archived(self) -> Self {
        self.state(|budget, _| budget.archived_at(laravel::now().timestamp()))
    }

    #[must_use]
    pub fn fixed(self) -> Self {
        self.state(|budget, _| budget.expense_type(BudgetExpenseType::Fixed))
    }

    #[must_use]
    pub fn catch_all(self) -> Self {
        self.state(|budget, _| budget.is_catch_all(true))
    }
}
