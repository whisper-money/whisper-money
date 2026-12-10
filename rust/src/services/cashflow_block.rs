//! `App\Services\CashflowBlockQuery`: which transactions make up each block of a cashflow period.
//! The cashflow summary adds up these rows and the transactions list shows them, so a block's
//! figure and its list can't disagree.

use laravel::db::{self, Condition, col};
use laravel::model::Relation;
use laravel::str::Uuid;
use laravel::time::civil::Date;

use crate::enums::{AccountType, BudgetExpenseType, CashflowBlock, CategoryType};
use crate::models::concerns::SoftDeletes;
use crate::models::{Budget, BudgetPeriod, Category, Label, Transaction};

/// The categories (children included) and labels some budgets track.
#[derive(Default)]
struct Tracked {
    categories: Vec<Uuid>,
    labels: Vec<Uuid>,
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
pub async fn condition(block: CashflowBlock, user_id: Uuid, from: Date, to: Date) -> laravel::Result<Condition> {
    let in_period = Transaction::user_id.eq(user_id) & Transaction::transaction_date.between(from, to);
    let rows = db::table("transactions")
        .join("accounts", col("accounts.id").eq(col("transactions.account_id")))
        .filter(
            in_period.clone()
                & Transaction::not_deleted()
                & (col("accounts.archived_at").is_null()
                    | db::raw!("transactions.transaction_date < date(accounts.archived_at)")),
        )
        .select(["transactions.id"]);

    let rows = match block {
        CashflowBlock::Saved => rows.filter(set_aside_into(CategoryType::Savings)),
        CashflowBlock::Invested => rows.filter(set_aside_into(CategoryType::Investment)),
        CashflowBlock::Fixed => {
            let fixed = tracked(user_id, from, to, BudgetExpenseType::Fixed).await?;
            rows.filter(Transaction::expense_side() & tracked_by(&fixed))
        }
        CashflowBlock::Variable => {
            let variable = tracked(user_id, from, to, BudgetExpenseType::Variable).await?;
            let fixed = tracked(user_id, from, to, BudgetExpenseType::Fixed).await?;
            rows.filter(Transaction::expense_side() & tracked_by(&variable) & not_tracked_by(&fixed))
        }
        CashflowBlock::General => {
            let fixed = tracked(user_id, from, to, BudgetExpenseType::Fixed).await?;
            let variable = tracked(user_id, from, to, BudgetExpenseType::Variable).await?;
            rows.filter(Transaction::expense_side() & not_tracked_by(&fixed) & not_tracked_by(&variable))
        }
    };

    Ok(in_period & col("transactions.id").is_in(db::table(db::sub(rows, "cashflow_block_rows")).select(["id"])))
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

/// What the owner's non-catch-all `kind` budgets with a period in the range track. Archived budgets
/// count: they tracked the periods they had.
async fn tracked(user_id: Uuid, from: Date, to: Date, kind: BudgetExpenseType) -> laravel::Result<Tracked> {
    let budgets = Budget::query()
        .filter(
            Budget::user_id.eq(user_id)
                & Budget::not_deleted()
                & Budget::is_catch_all.eq(false)
                & Budget::expense_type.eq(kind)
                & Budget::periods.exists_where(BudgetPeriod::overlapping(from, to)),
        )
        .with((Budget::categories, Budget::labels))
        .get()
        .await?;

    let mut tracked = Tracked::default();
    for budget in &budgets {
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
