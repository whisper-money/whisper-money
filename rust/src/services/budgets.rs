//! `App\Services\BudgetService`: creating, editing, archiving and deleting a budget, so every
//! surface seeds periods, backfills history and moves the allocated amount the same way.
//!
//! Partial: `createRules()`, `updateRules()` and `trackingRefusals()` serve the MCP tools too
//! (D9), which aren't ported yet; `/api/v1/budgets` checks them in its handler.

use laravel::db;
use laravel::model::{create, update};
use laravel::str::Uuid;
use laravel::time::civil::Date;
use laravel::validation::invalid;

use crate::enums::{BudgetExpenseType, BudgetPeriodType, RolloverType};
use crate::jobs::{AssignHistoricalTransactionsToBudget, RebuildCatchAllBudgetPeriods};
use crate::models::{Budget, BudgetPeriod, Label, User, UserSetting};
use crate::services::budget_periods;
use crate::services::budget_transactions::BudgetTransactions;

/// The plain fields of a new budget; the categories and labels it tracks come apart.
#[derive(Clone, Debug)]
pub struct NewBudget {
    pub name: String,
    pub period_type: BudgetPeriodType,
    pub period_start_day: Option<i32>,
    pub rollover_type: RolloverType,
    pub expense_type: BudgetExpenseType,
    pub is_catch_all: bool,
}

/// What an edit sends; a field left `None` keeps its value. `period_start_day` is `Some(None)`
/// when the edit clears it.
#[derive(Clone, Debug, Default)]
pub struct BudgetChanges {
    pub name: Option<String>,
    pub period_type: Option<BudgetPeriodType>,
    pub period_start_day: Option<Option<i32>>,
    pub rollover_type: Option<RolloverType>,
    pub expense_type: Option<BudgetExpenseType>,
}

/// Creates a budget with its current and previous period, then backfills both with the
/// transactions already in range (`create`). An archived label isn't tracked by a new budget.
///
/// # Errors
///
/// Fails with a validation error on `label_ids` when one of them is archived, and when the
/// database can't be read or written or the jobs can't be queued.
pub async fn create(
    user: &User,
    input: NewBudget,
    allocated_amount: i64,
    category_ids: &[Uuid],
    label_ids: &[Uuid],
) -> laravel::Result<Budget> {
    ensure_assignable(label_ids).await?;

    let (budget, period, previous_period) = db::transaction(async |_| {
        let setting = UserSetting::query()
            .filter(UserSetting::user_id.eq(user.id))
            .first()
            .await?;
        let mut budget = create!(Budget {
            user_id: user.id,
            name: &input.name,
            period_type: input.period_type,
            period_start_day: input.period_start_day,
            rollover_type: input.rollover_type,
            // A catch-all takes whatever no other budget covers, so it has no kind of its own.
            expense_type: if input.is_catch_all {
                BudgetExpenseType::Variable
            } else {
                input.expense_type
            },
            is_catch_all: input.is_catch_all,
            notify_on_new_transaction: setting
                .as_ref()
                .is_some_and(|setting| setting.budget_notify_on_new_transaction),
            notify_on_close_to_limit: setting
                .as_ref()
                .is_none_or(|setting| setting.budget_notify_on_close_to_limit),
            notify_on_over_limit: setting
                .as_ref()
                .is_none_or(|setting| setting.budget_notify_on_over_limit),
        })
        .await?;
        budget.categories().sync(category_ids).await?;
        budget.labels().sync(label_ids).await?;

        let period = budget_periods::generate_period(&mut budget, Some(allocated_amount), None, true).await?;
        let previous =
            budget_periods::generate_previous_period(&mut budget, &period, Some(allocated_amount), true).await?;

        Ok((budget, period, previous))
    })
    .await?;

    for period in [period, previous_period] {
        AssignHistoricalTransactionsToBudget {
            budget: budget.clone(),
            period,
        }
        .dispatch()
        .await?;
    }
    rebuild_catch_all_around(&budget).await?;

    Ok(budget)
}

/// Edits a budget (`update`). A new allocated amount applies to the period in progress and every
/// later one: editing the limit changes what is left to spend now.
///
/// # Errors
///
/// Fails when the database can't be read or written.
pub async fn update(budget: &mut Budget, changes: BudgetChanges, allocated_amount: Option<i64>) -> laravel::Result<()> {
    db::transaction(async |_| {
        // Only what differs, as Eloquent's dirty check: an edit changing nothing writes nothing,
        // `updated_at` included.
        let name = changes.name.filter(|name| *name != budget.name);
        let period_type = changes.period_type.filter(|kind| *kind != budget.period_type);
        let period_start_day = changes.period_start_day.filter(|day| *day != budget.period_start_day);
        let rollover_type = changes.rollover_type.filter(|kind| *kind != budget.rollover_type);
        let is_catch_all = budget.is_catch_all;
        let expense_type = changes
            .expense_type
            .map(|kind| {
                if is_catch_all {
                    BudgetExpenseType::Variable
                } else {
                    kind
                }
            })
            .filter(|kind| *kind != budget.expense_type);

        if name.is_some()
            || period_type.is_some()
            || period_start_day.is_some()
            || rollover_type.is_some()
            || expense_type.is_some()
        {
            let mut row = budget.update();
            if let Some(name) = &name {
                row = row.name(name);
            }
            if let Some(period_type) = period_type {
                row = row.period_type(period_type);
            }
            if let Some(period_start_day) = period_start_day {
                row = row.period_start_day(period_start_day);
            }
            if let Some(rollover_type) = rollover_type {
                row = row.rollover_type(rollover_type);
            }
            if let Some(expense_type) = expense_type {
                row = row.expense_type(expense_type);
            }
            row.await?;
        }

        if let Some(allocated_amount) = allocated_amount {
            budget.load_missing(Budget::user).await?;
            BudgetPeriod::query()
                .filter(BudgetPeriod::budget_id.eq(budget.id) & BudgetPeriod::end_date.ge(budget.owner_today()))
                .update()
                .allocated_amount(allocated_amount)
                .await?;
        }

        Ok(())
    })
    .await
}

/// Soft-deletes a budget; the catch-all takes back what it used to claim (`delete`).
///
/// # Errors
///
/// Fails when the database can't be written or the rebuild can't be queued.
pub async fn delete(budget: &mut Budget) -> laravel::Result<()> {
    update!(budget {
        deleted_at: Some(laravel::now().timestamp())
    })
    .await?;

    rebuild_catch_all_around(budget).await
}

/// Archives a budget, one-way (`archive`): it stops counting from today on and the catch-all takes
/// over from that day. What it counted before stays with it.
///
/// # Errors
///
/// Fails when the database can't be written or the rebuild can't be queued.
pub async fn archive(budget: &mut Budget) -> laravel::Result<()> {
    db::transaction(async |_| {
        update!(budget {
            archived_at: Some(laravel::now().timestamp())
        })
        .await?;

        if !budget.is_catch_all {
            BudgetTransactions::release_from_archive_day(budget).await?;
        }

        Ok(())
    })
    .await?;

    rebuild_catch_all_around(budget).await
}

/// Re-derives the user's catch-all periods over the stretch the budget's periods cover, once what
/// it claims there changed (`rebuildCatchAllAround`).
async fn rebuild_catch_all_around(budget: &Budget) -> laravel::Result<()> {
    if budget.is_catch_all {
        return Ok(());
    }

    let periods = BudgetPeriod::query().filter(BudgetPeriod::budget_id.eq(budget.id));
    let from: Option<Date> = periods.clone().min(BudgetPeriod::start_date).await?;
    let to: Option<Date> = periods.max(BudgetPeriod::end_date).await?;
    if let (Some(from), Some(to)) = (from, to) {
        RebuildCatchAllBudgetPeriods {
            user_id: budget.user_id.to_string(),
            from: from.to_string(),
            to: to.to_string(),
        }
        .dispatch()
        .await?;
    }

    Ok(())
}

/// `ArchivedLabelGuard::ensureAssignable($labelIds)`: refuses, under `label_ids`, a write that
/// adds an archived label.
async fn ensure_assignable(label_ids: &[Uuid]) -> laravel::Result<()> {
    if let Some(label) = Label::first_newly_archived(label_ids, &[]).await? {
        invalid!(label_ids => label.archived_message());
    }

    Ok(())
}
