//! `App\Services\SavingsGoals\SavingsGoalPeriodService` and `MonthlyTargetResolver`: the month
//! lifecycle of a monthly savings goal. A period opens with a copy of the target in force and
//! closes once the month is over, freezing that target for good. Months are the owner's calendar
//! months.
//!
//! Every step is safe to repeat: opening finds the existing row on the (goal, month) key, and
//! closing only claims a period nobody closed yet.

use std::collections::HashMap;

use laravel::db::{self, Condition, col};
use laravel::model::{create, update};
use laravel::numeric::Decimal;
use laravel::time::ToSpan;
use laravel::time::civil::Date;

use crate::enums::MonthlyTargetType;
use crate::models::concerns::SoftDeletes;
use crate::models::{SavingsGoal, SavingsGoalPeriod, Transaction};
use crate::services::cashflow_aggregate::{self, CashflowAggregate};
use crate::services::period::Period;
use crate::support::money::php_round;

/// How many complete months before the opened one make up a share-of-income target's base.
const INCOME_BASE_MONTHS: i32 = 3;

/// A month's target before or after it is stored: what a period holds, or what a month a read
/// finds without a period would open with.
#[derive(Clone, Debug)]
pub struct MonthTarget {
    pub month: Date,
    pub target_type: MonthlyTargetType,
    pub target_amount: Option<i64>,
    pub target_rate: Option<Decimal>,
    /// `None` while a share-of-income target is followed live.
    pub resolved_target_amount: Option<i64>,
    pub income_base: Option<i64>,
}

impl From<&SavingsGoalPeriod> for MonthTarget {
    fn from(period: &SavingsGoalPeriod) -> Self {
        Self {
            month: period.month,
            target_type: period.target_type,
            target_amount: period.target_amount,
            target_rate: period.target_rate.clone(),
            resolved_target_amount: period.resolved_target_amount,
            income_base: period.income_base,
        }
    }
}

/// `MonthlyTargetResolver`: a monthly goal's target as money for a month. Income figures are
/// memoized for the life of the value, as PHP's instance does for a request or a command run.
#[derive(Default)]
pub struct Targets {
    income: HashMap<String, Option<i64>>,
}

impl Targets {
    /// The frozen target of a month that is opening and the income it came from: both `None`
    /// while a share-of-income target has no income to stand on yet.
    async fn resolve_at_open(
        &mut self,
        goal: &SavingsGoal,
        month: Date,
    ) -> laravel::Result<(Option<i64>, Option<i64>)> {
        if goal.monthly_target_type != Some(MonthlyTargetType::IncomeRate) {
            return Ok((Some(goal.monthly_target_amount.unwrap_or(0)), None));
        }

        let base = self.average_income_before(goal, month).await?;

        Ok((
            base.map(|base| apply_rate(goal.monthly_target_rate.as_ref(), base)),
            base,
        ))
    }

    /// The target a month is held to right now and the income behind it: the frozen pair, or the
    /// rate applied to what came in that month so far (`current`).
    ///
    /// # Errors
    ///
    /// Fails when the month's income can't be read.
    pub async fn current(&mut self, period: &MonthTarget, goal: &SavingsGoal) -> laravel::Result<(i64, Option<i64>)> {
        if let Some(resolved) = period.resolved_target_amount {
            return Ok((resolved, period.income_base));
        }
        if period.target_type == MonthlyTargetType::Amount {
            return Ok((period.target_amount.unwrap_or(0), None));
        }

        let income = self.income_in(goal, period.month).await?;

        Ok((apply_rate(period.target_rate.as_ref(), income), Some(income)))
    }

    /// Average monthly income over the up-to-three complete months before `month`, counting only
    /// months the goal's space already had data in. `None` without such a month, or when they
    /// brought in nothing: a target of 0 would be met by saving nothing.
    async fn average_income_before(&mut self, goal: &SavingsGoal, month: Date) -> laravel::Result<Option<i64>> {
        let key = format!(
            "average|{}|{:?}|{}",
            goal.user_id,
            goal.space_id,
            month.strftime("%Y-%m")
        );
        if let Some(cached) = self.income.get(&key) {
            return Ok(*cached);
        }

        let last_complete = month.first_of_month().saturating_sub(1.month());
        let average = match first_activity_month(goal).await? {
            Some(first) if first <= last_complete => {
                let from = last_complete
                    .saturating_sub((INCOME_BASE_MONTHS - 1).months())
                    .max(first);
                let mut months = Vec::new();
                let mut cursor = from;
                while cursor <= last_complete {
                    months.push(month_income(goal, cursor).await?);
                    cursor = cursor.saturating_add(1.month());
                }
                #[allow(clippy::cast_precision_loss, reason = "minor units fit an f64")]
                let average = php_round(months.iter().sum::<i64>() as f64 / months.len().max(1) as f64);
                #[allow(clippy::cast_possible_truncation, reason = "an average of minor units")]
                Some(average as i64).filter(|average| *average > 0)
            }
            _ => None,
        };
        self.income.insert(key, average);

        Ok(average)
    }

    /// Income of one calendar month, at least 0.
    async fn income_in(&mut self, goal: &SavingsGoal, month: Date) -> laravel::Result<i64> {
        let key = format!("month|{}|{:?}|{}", goal.user_id, goal.space_id, month.strftime("%Y-%m"));
        if let Some(Some(cached)) = self.income.get(&key) {
            return Ok(*cached);
        }

        let income = month_income(goal, month).await?.max(0);
        self.income.insert(key, Some(income));

        Ok(income)
    }
}

/// A share of an income, in minor units (`applyRate`).
#[must_use]
pub fn apply_rate(rate: Option<&Decimal>, base: i64) -> i64 {
    let rate = rate.and_then(Decimal::to_f64).unwrap_or(0.0);
    #[allow(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        reason = "minor units fit an f64"
    )]
    let share = php_round(base as f64 * rate / 100.0) as i64;

    share
}

/// The rows of the goal's space: every member's, or the owner's without a space.
fn space_rows(goal: &SavingsGoal) -> Condition {
    goal.space_id.map_or_else(
        || Transaction::user_id.eq(goal.user_id),
        |space_id| Transaction::space_id.eq(space_id),
    )
}

/// What came in during the calendar month starting on `month`, in the owner's currency, as the
/// cashflow summary counts income (`CashflowSummaryService::forMonths`).
///
/// Fails, as PHP's `$goal->user->currency_code` does, when the goal's owner no longer exists: their
/// soft-deleted row reads as no owner at all.
async fn month_income(goal: &SavingsGoal, month: Date) -> laravel::Result<i64> {
    if goal.user.is_deleted() {
        return Err(laravel::Error::msg("the goal's owner no longer exists"));
    }
    let period = Period::new(month, month.last_of_month());
    let window = space_rows(goal) & Transaction::transaction_date.between(month, month.last_of_month());
    let compared = cashflow_aggregate::compared(window, &goal.user.currency_code, period, period.previous()).await?;

    Ok(CashflowAggregate::total(
        compared.current.iter().filter(|aggregate| aggregate.is_income_side()),
    ))
}

/// The month of the earliest transaction of the goal's space that counts towards totals.
async fn first_activity_month(goal: &SavingsGoal) -> laravel::Result<Option<Date>> {
    let earliest: Option<Date> = db::table("transactions")
        .join("accounts", col("accounts.id").eq(col("transactions.account_id")))
        .filter(space_rows(goal) & Transaction::not_deleted() & Transaction::without_archived_account_activity())
        .min("transactions.transaction_date")
        .await?;

    Ok(earliest.map(|day| day.first_of_month()))
}

/// What a month opening for the goal would hold (`targetAttributes`).
async fn opening_target(targets: &mut Targets, goal: &SavingsGoal, month: Date) -> laravel::Result<MonthTarget> {
    let (resolved_target_amount, income_base) = targets.resolve_at_open(goal, month).await?;

    Ok(MonthTarget {
        month,
        target_type: goal.monthly_target_type.unwrap_or(MonthlyTargetType::Amount),
        target_amount: goal.monthly_target_amount,
        target_rate: goal.monthly_target_rate.clone(),
        resolved_target_amount,
        income_base,
    })
}

/// Opens the goal's month holding `day`, or returns the period it already has (`openPeriod`).
///
/// # Errors
///
/// Fails when the periods or the income can't be read, or the period can't be written.
pub async fn open_period(targets: &mut Targets, goal: &SavingsGoal, day: Date) -> laravel::Result<SavingsGoalPeriod> {
    let month = day.first_of_month();
    let existing = SavingsGoalPeriod::query()
        .filter(SavingsGoalPeriod::savings_goal_id.eq(goal.id) & SavingsGoalPeriod::month.eq(month))
        .first()
        .await?;
    if let Some(existing) = existing {
        return Ok(existing);
    }

    let target = opening_target(targets, goal, month).await?;

    create!(SavingsGoalPeriod {
        savings_goal_id: goal.id,
        month: month,
        target_type: target.target_type,
        target_amount: target.target_amount,
        target_rate: target.target_rate,
        resolved_target_amount: target.resolved_target_amount,
        income_base: target.income_base,
    })
    .await
}

/// Carries an edited target onto the month in progress; months already over keep theirs
/// (`syncCurrentPeriod`). A share of income edited into another share keeps the income the
/// month opened with and only applies the new rate.
///
/// # Errors
///
/// Fails when the periods or the income can't be read, or a period can't be written.
pub async fn sync_current_period(targets: &mut Targets, goal: &SavingsGoal) -> laravel::Result<()> {
    advance(targets, goal).await?;
    let mut period = open_period(targets, goal, goal.owner_today()).await?;
    if period.closed_at.is_some() {
        return Ok(());
    }

    let stays_share_of_income = period.target_type == MonthlyTargetType::IncomeRate
        && goal.monthly_target_type == Some(MonthlyTargetType::IncomeRate);
    if stays_share_of_income {
        let resolved = period
            .income_base
            .map(|base| apply_rate(goal.monthly_target_rate.as_ref(), base));
        return update!(period {
            target_rate: goal.monthly_target_rate.clone(),
            resolved_target_amount: resolved,
        })
        .await;
    }

    let target = opening_target(targets, goal, period.month).await?;
    update!(period {
        target_type: target.target_type,
        target_amount: target.target_amount,
        target_rate: target.target_rate,
        resolved_target_amount: target.resolved_target_amount,
        income_base: target.income_base,
    })
    .await
}

/// Brings a goal up to today: opens every month since its creation month that has no period yet,
/// gaps included, then closes every month that is over (`advance`). Returns how many months this
/// call closed.
///
/// # Errors
///
/// Fails when the periods or the income can't be read, or a period can't be written.
pub async fn advance(targets: &mut Targets, goal: &SavingsGoal) -> laravel::Result<usize> {
    let opened: Vec<Date> = SavingsGoalPeriod::query()
        .filter(SavingsGoalPeriod::savings_goal_id.eq(goal.id))
        .pluck(SavingsGoalPeriod::month)
        .await?;
    for month in missing_months(goal, &opened) {
        open_period(targets, goal, month).await?;
    }

    close_open_periods(targets, goal, Some(goal.owner_today().first_of_month())).await
}

/// The months a read finds without a period, holding the target they would open with
/// (`pendingPeriods`). Reading never writes.
///
/// # Errors
///
/// Fails when the income can't be read.
pub async fn pending_periods(
    targets: &mut Targets,
    goal: &SavingsGoal,
    opened: &[Date],
) -> laravel::Result<Vec<MonthTarget>> {
    let mut pending = Vec::new();
    for month in missing_months(goal, opened) {
        pending.push(opening_target(targets, goal, month).await?);
    }

    Ok(pending)
}

/// Every month from the goal's creation month through the current one not among `opened`.
fn missing_months(goal: &SavingsGoal, opened: &[Date]) -> Vec<Date> {
    let current = goal.owner_today().first_of_month();
    let mut missing = Vec::new();
    let mut cursor = goal.created_month();
    while cursor <= current {
        if !opened.iter().any(|month| month.first_of_month() == cursor) {
            missing.push(cursor);
        }
        cursor = cursor.saturating_add(1.month());
    }

    missing
}

/// Closes every open month of the goal, or only those before `before`, freezing each target: a
/// share of income still followed live freezes at the month's income so far (`closeOpenPeriods`).
/// Only a period nobody closed yet is claimed, so overlapping runs close it once. Returns how many
/// this call closed.
///
/// # Errors
///
/// Fails when the periods or the income can't be read, or a period can't be written.
pub async fn close_open_periods(
    targets: &mut Targets,
    goal: &SavingsGoal,
    before: Option<Date>,
) -> laravel::Result<usize> {
    let mut open = SavingsGoalPeriod::savings_goal_id.eq(goal.id) & SavingsGoalPeriod::closed_at.is_null();
    if let Some(before) = before {
        open &= SavingsGoalPeriod::month.lt(before);
    }
    let periods = SavingsGoalPeriod::query()
        .filter(open)
        .order_by(SavingsGoalPeriod::month)
        .get()
        .await?;

    let mut closed = 0;
    for period in &periods {
        let (target, income_base) = targets.current(&period.into(), goal).await?;
        let now = laravel::now().timestamp();
        closed += SavingsGoalPeriod::query()
            .filter(SavingsGoalPeriod::id.eq(period.id) & SavingsGoalPeriod::closed_at.is_null())
            .update()
            .resolved_target_amount(Some(target))
            .income_base(income_base)
            .closed_at(Some(now))
            .updated_at(Some(now))
            .await?;
    }

    Ok(usize::try_from(closed).unwrap_or(usize::MAX))
}
