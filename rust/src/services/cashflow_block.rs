//! `App\Services\CashflowBlockQuery`: which transactions make up each block of a cashflow period.
//! The cashflow summary adds up these rows and the transactions list shows them, so a block's
//! figure and its list can't disagree.

use laravel::db::{self, Condition, col};
use laravel::model::Relation;
use laravel::str::Uuid;

use crate::enums::{AccountType, BudgetExpenseType, CashflowBlock, CategoryType};
use crate::models::concerns::SoftDeletes;
use crate::models::{Budget, BudgetPeriod, Category, Label, Transaction};
use crate::services::period::Period;

/// The categories (children included) and labels some budgets track.
#[derive(Default)]
struct Tracked {
    categories: Vec<Uuid>,
    labels: Vec<Uuid>,
}

impl Tracked {
    fn is_empty(&self) -> bool {
        self.categories.is_empty() && self.labels.is_empty()
    }
}

/// What the owner's budgets of each expense type track over a period (`trackedIds()`): read once
/// for every block of it.
#[derive(Default)]
pub struct TrackedIds {
    fixed: Tracked,
    variable: Tracked,
}

impl TrackedIds {
    /// Whether `block` is empty by construction, as no budget of its type tracks anything: a caller
    /// may skip its query (`isTriviallyEmpty()`).
    #[must_use]
    pub fn leave_empty(&self, block: CashflowBlock) -> bool {
        match block {
            CashflowBlock::Fixed => self.fixed.is_empty(),
            CashflowBlock::Variable => self.variable.is_empty(),
            CashflowBlock::General | CashflowBlock::Saved | CashflowBlock::Invested => false,
        }
    }
}

/// The owner's rows in `block` over `from..=to`: those counting towards totals, on the expense side
/// for the expense blocks, and set aside into the block's category type for the saved and invested
/// ones. `fixed` is what a fixed budget tracks, `variable` what a variable one tracks and no fixed
/// one does, `general` what no budget tracks; catch-all budgets are left out.
///
/// It runs as an id subquery over a derived table, so it composes with any other filter and a bulk
/// update may filter the table it writes to; the outer condition repeats the owner and the range so
/// MySQL reads those rows by index.
///
/// # Errors
///
/// Fails when the budgets or the categories under them can't be read.
pub async fn condition(block: CashflowBlock, user_id: Uuid, period: Period) -> laravel::Result<Condition> {
    let tracked = match block {
        CashflowBlock::Saved | CashflowBlock::Invested => TrackedIds::default(),
        CashflowBlock::Fixed | CashflowBlock::Variable | CashflowBlock::General => tracked_ids(user_id, period).await?,
    };

    Ok(condition_tracking(&tracked, block, user_id, period))
}

/// [`condition`], with what the budgets track over that same period already read.
#[must_use]
pub fn condition_tracking(tracked: &TrackedIds, block: CashflowBlock, user_id: Uuid, period: Period) -> Condition {
    let TrackedIds { fixed, variable } = tracked;
    let in_period = Transaction::user_id.eq(user_id) & period.transactions();
    let rows = db::table("transactions")
        .join("accounts", col("accounts.id").eq(col("transactions.account_id")))
        .filter(in_period.clone() & Transaction::not_deleted() & Transaction::without_archived_account_activity())
        .select(["transactions.id"]);

    let rows = match block {
        CashflowBlock::Saved => rows.filter(set_aside_into(CategoryType::Savings)),
        CashflowBlock::Invested => rows.filter(set_aside_into(CategoryType::Investment)),
        CashflowBlock::Fixed => rows.filter(Transaction::expense_side() & tracked_by(fixed)),
        CashflowBlock::Variable => {
            rows.filter(Transaction::expense_side() & tracked_by(variable) & not_tracked_by(fixed))
        }
        CashflowBlock::General => {
            rows.filter(Transaction::expense_side() & not_tracked_by(fixed) & not_tracked_by(variable))
        }
    };

    in_period & col("transactions.id").is_in(db::table(db::sub(rows, "cashflow_block_rows")).select(["id"]))
}

/// `scopeSetAsideInto`: booked to a `kind` category, minus the legs on a live savings, investment
/// or retirement account, which the leg on the other account already counts.
fn set_aside_into(kind: CategoryType) -> Condition {
    let set_aside_accounts: Vec<&str> = AccountType::ALL
        .into_iter()
        .filter(|account_type| account_type.is_set_aside())
        .map(AccountType::as_str)
        .collect();

    Transaction::category.exists_where(Category::r#type.eq(kind))
        & !(col("accounts.deleted_at").is_null() & col("accounts.type").is_in(set_aside_accounts))
}

fn tracked_by(tracked: &Tracked) -> Condition {
    Transaction::category_id.is_in(tracked.categories.clone())
        | Transaction::labels.exists_where(Label::id.is_in(tracked.labels.clone()))
}

/// Spelled out rather than negating [`tracked_by`]: an uncategorized row's `category_id IN (…)` is
/// NULL, and negating NULL would drop the row instead of keeping it.
fn not_tracked_by(tracked: &Tracked) -> Condition {
    (Transaction::category_id.is_null() | Transaction::category_id.is_not_in(tracked.categories.clone()))
        & !Transaction::labels.exists_where(Label::id.is_in(tracked.labels.clone()))
}

/// What the owner's non-catch-all budgets with a period in the range track, by expense type.
/// Archived budgets count: they tracked the periods they had.
///
/// # Errors
///
/// Fails when the budgets or the categories under them can't be read.
pub async fn tracked_ids(user_id: Uuid, period: Period) -> laravel::Result<TrackedIds> {
    let (from, to) = (period.from.date(), period.to.date());
    let budgets = Budget::query()
        .filter(
            Budget::user_id.eq(user_id)
                & Budget::not_deleted()
                & Budget::is_catch_all.eq(false)
                & Budget::periods.exists_where(BudgetPeriod::overlapping(from, to)),
        )
        .with((Budget::categories, Budget::labels))
        .get()
        .await?;

    Ok(TrackedIds {
        fixed: tracked_as(user_id, &budgets, BudgetExpenseType::Fixed).await?,
        variable: tracked_as(user_id, &budgets, BudgetExpenseType::Variable).await?,
    })
}

async fn tracked_as(user_id: Uuid, budgets: &[Budget], kind: BudgetExpenseType) -> laravel::Result<Tracked> {
    let mut tracked = Tracked::default();
    for budget in budgets.iter().filter(|budget| budget.expense_type == kind) {
        tracked
            .categories
            .extend(budget.categories.iter().map(|category| category.id));
        for label in budget.labels.iter() {
            if !tracked.labels.contains(&label.id) {
                tracked.labels.push(label.id);
            }
        }
    }
    tracked.categories = Category::expand(user_id, &tracked.categories).await?;

    Ok(tracked)
}
