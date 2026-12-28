//! `App\Services\SavingsGoals\MonthlySavingsGoalStats`, with `MonthlySavingsGoalTotals` and
//! `CurrentMonthSavings`' running goals and last month: where a monthly goal stands, month by
//! month.
//!
//! What was saved is summed live from the tagged transactions, so a transaction that syncs after
//! its month closed still moves that month; only the target is frozen, on the period. A month is
//! judged once it is over, with no carry-over. A partial or archived month is shown, never judged.
//!
//! `SavingsGoalPresenter`'s API shape lives with `/api/v1/savings-goals`
//! (`http::handlers::api_v1::savings_goals`).
//!
//! Partial: its MCP shape (D9) is not ported.

use std::collections::{BTreeMap, HashMap};

use laravel::model::ModelList;
use laravel::numeric::Decimal;
use laravel::str::Uuid;
use laravel::time::ToSpan;
use laravel::time::civil::Date;
use serde::Serialize;
use serde_json::{Value, json};

use crate::enums::{MonthlyTargetType, SavingsGoalMonthStatus};
use crate::models::concerns::{Archivable, SoftDeletes};
use crate::models::{SavingsGoal, SavingsGoalPeriod, User, decimal_number};
use crate::services::savings_goals::periods::{self, MonthTarget, Targets};
use crate::support::dates::year_month;

/// One month of a goal's history.
#[derive(Clone, Debug, Serialize)]
pub struct MonthEntry {
    pub month: String,
    pub target_type: MonthlyTargetType,
    pub target_amount: Option<i64>,
    #[serde(serialize_with = "decimal_number::serialize_option")]
    pub target_rate: Option<Decimal>,
    pub income_base: Option<i64>,
    pub is_live_target: bool,
    pub target: i64,
    pub saved: i64,
    pub difference: i64,
    pub status: SavingsGoalMonthStatus,
}

/// The month in progress, with what is left to save and the days left.
#[derive(Clone, Debug, Serialize)]
pub struct CurrentMonth {
    #[serde(flatten)]
    pub entry: MonthEntry,
    pub remaining: i64,
    pub days_left: i32,
}

/// A monthly goal's stats, as the pages read them.
#[derive(Clone, Debug, Serialize)]
pub struct Monthly {
    pub current: Option<CurrentMonth>,
    pub history: Vec<MonthEntry>,
    pub months_met: usize,
    pub months_closed: usize,
    pub cumulative_difference: i64,
    pub cumulative_saved: i64,
    pub cumulative_target: i64,
    pub streak: usize,
    pub best_streak: usize,
}

/// The stats of one goal (`forGoal`). The goal's `user` must be loaded.
///
/// # Errors
///
/// Fails when the periods, the contributions or the income can't be read.
pub async fn for_goal(goal: &SavingsGoal) -> laravel::Result<Monthly> {
    let mut stats = for_goals(std::slice::from_ref(goal)).await?;

    Ok(stats.remove(&goal.id).unwrap_or_else(|| summarize(goal, Vec::new())))
}

/// The stats of several goals of one user, every goal's contributions read in one query
/// (`forGoals`). Their `user` must be loaded.
///
/// # Errors
///
/// Fails when the periods, the contributions or the income can't be read.
pub async fn for_goals(goals: &[SavingsGoal]) -> laravel::Result<HashMap<Uuid, Monthly>> {
    let ids: Vec<Uuid> = goals.iter().map(|goal| goal.id).collect();
    let mut stored: HashMap<Uuid, Vec<SavingsGoalPeriod>> = HashMap::new();
    if !ids.is_empty() {
        for period in SavingsGoalPeriod::query()
            .filter(SavingsGoalPeriod::savings_goal_id.is_in(ids))
            .order_by(SavingsGoalPeriod::month)
            .get()
            .await?
        {
            stored.entry(period.savings_goal_id).or_default().push(period);
        }
    }
    let saved = saved_by_month(goals, &stored).await?;

    let mut targets = Targets::default();
    let mut stats = HashMap::new();
    for goal in goals {
        let periods = stored.remove(&goal.id).unwrap_or_default();
        let mut months: Vec<MonthTarget> = periods.iter().map(MonthTarget::from).collect();
        if !goal.is_archived() {
            let opened: Vec<Date> = periods.iter().map(|period| period.month).collect();
            months.extend(periods::pending_periods(&mut targets, goal, &opened).await?);
            months.sort_by_key(|month| month.month);
        }

        let no_savings = HashMap::new();
        let saved = goal.label_id.and_then(|id| saved.get(&id)).unwrap_or(&no_savings);
        let mut history = Vec::with_capacity(months.len());
        for month in &months {
            history.push(entry(&mut targets, goal, month, saved).await?);
        }
        stats.insert(goal.id, summarize(goal, history));
    }

    Ok(stats)
}

async fn entry(
    targets: &mut Targets,
    goal: &SavingsGoal,
    month: &MonthTarget,
    saved_by_month: &HashMap<String, i64>,
) -> laravel::Result<MonthEntry> {
    let key = year_month(month.month);
    let saved = saved_by_month.get(&key).copied().unwrap_or(0);
    let (target, income_base) = targets.current(month, goal).await?;

    Ok(MonthEntry {
        month: key,
        target_type: month.target_type,
        target_amount: month.target_amount,
        target_rate: month.target_rate.clone(),
        income_base,
        is_live_target: month.resolved_target_amount.is_none(),
        target,
        saved,
        difference: saved - target,
        status: status(goal, month.month, saved, target),
    })
}

fn status(goal: &SavingsGoal, month: Date, saved: i64, target: i64) -> SavingsGoalMonthStatus {
    if goal.started_late_in(month) {
        SavingsGoalMonthStatus::Partial
    } else if goal.was_archived_in(month) {
        SavingsGoalMonthStatus::Archived
    } else if month >= goal.owner_today().first_of_month() {
        SavingsGoalMonthStatus::InProgress
    } else if reached(saved, target) {
        SavingsGoalMonthStatus::Met
    } else {
        SavingsGoalMonthStatus::Missed
    }
}

/// A target of nothing is met by definition, even in a month withdrawals left below zero.
fn reached(saved: i64, target: i64) -> bool {
    target <= 0 || saved >= target
}

fn summarize(goal: &SavingsGoal, history: Vec<MonthEntry>) -> Monthly {
    let judged: Vec<&MonthEntry> = history.iter().filter(|month| month.status.is_judged()).collect();
    let today = goal.owner_today();
    let current = (!goal.is_archived())
        .then(|| history.iter().find(|month| month.month == year_month(today)))
        .flatten()
        .map(|entry| CurrentMonth {
            entry: entry.clone(),
            remaining: (entry.target - entry.saved).max(0),
            days_left: (today.last_of_month() - today).get_days() + 1,
        });

    let (mut streak, mut best_streak) = (0, 0);
    for month in &judged {
        streak = if month.status == SavingsGoalMonthStatus::Met {
            streak + 1
        } else {
            0
        };
        best_streak = best_streak.max(streak);
    }

    Monthly {
        current,
        months_met: judged
            .iter()
            .filter(|month| month.status == SavingsGoalMonthStatus::Met)
            .count(),
        months_closed: judged.len(),
        cumulative_difference: judged.iter().map(|month| month.difference).sum(),
        cumulative_saved: judged.iter().map(|month| month.saved).sum(),
        cumulative_target: judged.iter().map(|month| month.target).sum(),
        streak,
        best_streak,
        history,
    }
}

/// Contributions per label and calendar month since the earliest stored period, grouped by day in
/// SQL and folded into months here.
async fn saved_by_month(
    goals: &[SavingsGoal],
    stored: &HashMap<Uuid, Vec<SavingsGoalPeriod>>,
) -> laravel::Result<HashMap<Uuid, HashMap<String, i64>>> {
    let mut label_ids: Vec<Uuid> = goals.iter().filter_map(|goal| goal.label_id).collect();
    label_ids.sort_unstable();
    label_ids.dedup();
    let first_month = stored.values().flatten().map(|period| period.month).min();
    let (false, Some(first_month)) = (label_ids.is_empty(), first_month) else {
        return Ok(HashMap::new());
    };

    let mut saved: HashMap<Uuid, HashMap<String, i64>> = HashMap::new();
    for row in SavingsGoal::contributions_by_day(label_ids, first_month).await? {
        *saved
            .entry(row.label_id)
            .or_default()
            .entry(year_month(row.day))
            .or_default() += row.total;
    }

    Ok(saved)
}

/// A user's monthly goals with their stats, oldest first (`present`), from goals read in the
/// order the pages list them.
///
/// # Errors
///
/// Fails when the owner, the periods, the contributions or the income can't be read.
pub async fn present(mut goals: Vec<SavingsGoal>) -> laravel::Result<Vec<(SavingsGoal, Monthly)>> {
    goals.load(SavingsGoal::user).await?;
    goals.sort_by_key(|goal| goal.created_at);
    let mut stats = for_goals(&goals).await?;

    Ok(goals
        .into_iter()
        .map(|goal| {
            let monthly = stats.remove(&goal.id).unwrap_or_else(|| summarize(&goal, Vec::new()));
            (goal, monthly)
        })
        .collect())
}

/// The user's monthly goals in the budgets index's order (`scopeListed`), archived ones too
/// unless `running_only`.
async fn listed_monthly_goals(user: &User, running_only: bool) -> laravel::Result<Vec<SavingsGoal>> {
    let mut scope = SavingsGoal::user_id.eq(user.id) & SavingsGoal::monthly() & SavingsGoal::not_deleted();
    if running_only {
        scope &= SavingsGoal::not_archived();
    }

    SavingsGoal::query()
        .filter(scope)
        .order_by(SavingsGoal::position)
        .order_by(SavingsGoal::name)
        .get()
        .await
}

/// The running monthly goals with this month only, as the dashboard card draws them
/// (`CurrentMonthSavings::runningGoals`).
///
/// # Errors
///
/// Fails when the goals or their stats can't be read.
pub async fn running_goals(user: &User) -> laravel::Result<Vec<Value>> {
    present(listed_monthly_goals(user, true).await?)
        .await?
        .into_iter()
        .map(|(goal, monthly)| {
            Ok(json!({
                "id": goal.id,
                "name": goal.name,
                "monthly": { "current": serde_json::to_value(monthly.current)? },
            }))
        })
        .collect()
}

/// How every monthly goal did last month on the owner's calendar, archived ones included:
/// `{month, met, total}`, or `None` when no goal was judged in it (`CurrentMonthSavings::lastMonth`).
///
/// # Errors
///
/// Fails when the goals or their stats can't be read.
pub async fn last_month(user: &User) -> laravel::Result<Option<Value>> {
    let goals = present(listed_monthly_goals(user, false).await?).await?;

    Ok(verdicts(&goals, user.local_today().saturating_sub(1.month())))
}

/// How the goals did in the month holding `day`, met of judged (`MonthlySavingsGoalTotals::verdicts`):
/// partial and archived months add nothing, and a month still running whose target follows an
/// income not in yet is not reached.
#[must_use]
pub fn verdicts(goals: &[(SavingsGoal, Monthly)], day: Date) -> Option<Value> {
    let totals = totals(goals, day, 1)?;

    (totals.month.total > 0)
        .then(|| json!({ "month": totals.month.month, "met": totals.month.met, "total": totals.month.total }))
}

/// Every monthly goal of the user, archived ones included, added up for the month holding `day`,
/// with the five months before it, oldest first (`MonthlySavingsGoalTotals::forMonth`). `None`
/// when no goal had any of those months.
///
/// # Errors
///
/// Fails when the goals or their stats can't be read.
pub async fn totals_for_month(user: &User, day: Date) -> laravel::Result<Option<Value>> {
    let goals = present(listed_monthly_goals(user, false).await?).await?;

    totals(&goals, day, 6)
        .map(serde_json::to_value)
        .transpose()
        .map_err(Into::into)
}

/// Every monthly goal that ran in the month holding `day`, each judged against that month's own
/// target, as the monthly summary freezes them (`SummaryBuilder::monthlyGoalsSection`). `None` when
/// no goal was judged that month.
///
/// # Errors
///
/// Fails when the goals or their stats can't be read.
pub async fn summary_section(user: &User, day: Date) -> laravel::Result<Option<Value>> {
    let goals = present(listed_monthly_goals(user, false).await?).await?;
    let Some(Totals { month, .. }) = totals(&goals, day, 1) else {
        return Ok(None);
    };
    if month.total == 0 {
        return Ok(None);
    }

    let goals: Vec<Value> = month
        .goals
        .iter()
        .flatten()
        .map(|goal| {
            json!({
                "name": goal.name,
                "saved": goal.saved,
                "target": goal.target,
                "difference": goal.difference,
                "met": goal.status == SavingsGoalMonthStatus::Met,
                "streak": goal.streak,
            })
        })
        .collect();

    Ok(Some(json!({
        "total": month.total,
        "met": month.met,
        "saved": month.saved,
        "target": month.target,
        "goals": goals,
    })))
}

/// A goal's month as the cashflow card lists it, with the streak the goal had reached by then.
#[derive(Serialize)]
struct GoalMonth {
    id: Uuid,
    name: String,
    saved: i64,
    target: i64,
    difference: i64,
    status: SavingsGoalMonthStatus,
    is_live_target: bool,
    streak: usize,
}

/// Every goal of one month added up; its `goals` only for the month asked for.
#[derive(Serialize)]
struct MonthTotals {
    month: String,
    saved: i64,
    target: i64,
    difference: i64,
    met: usize,
    total: usize,
    target_pending: bool,
    status: Option<SavingsGoalMonthStatus>,
    #[serde(skip_serializing_if = "Option::is_none")]
    goals: Option<Vec<GoalMonth>>,
}

impl MonthTotals {
    fn without_goals(&self) -> Self {
        Self {
            month: self.month.clone(),
            goals: None,
            ..*self
        }
    }
}

#[derive(Serialize)]
struct Totals {
    #[serde(flatten)]
    month: MonthTotals,
    history: Vec<MonthTotals>,
}

/// `forGoals`: the month holding `day` and the `history_months - 1` before it.
fn totals(goals: &[(SavingsGoal, Monthly)], day: Date, history_months: i32) -> Option<Totals> {
    let key = year_month(day);
    let from = year_month(
        day.first_of_month()
            .saturating_sub(i64::from(history_months - 1).months()),
    );

    let mut months: BTreeMap<String, Vec<GoalMonth>> = BTreeMap::new();
    for (goal, monthly) in goals {
        let mut run = 0;
        for entry in &monthly.history {
            if matches!(
                entry.status,
                SavingsGoalMonthStatus::Partial | SavingsGoalMonthStatus::Archived
            ) {
                continue;
            }
            run = if entry.status == SavingsGoalMonthStatus::Met {
                run + 1
            } else {
                0
            };
            if entry.month < from || entry.month > key {
                continue;
            }
            months.entry(entry.month.clone()).or_default().push(GoalMonth {
                id: goal.id,
                name: goal.name.clone(),
                saved: entry.saved,
                target: entry.target,
                difference: entry.difference,
                status: entry.status,
                is_live_target: entry.is_live_target,
                streak: run,
            });
        }
    }
    if months.is_empty() {
        return None;
    }

    let mut current = None;
    let mut history = Vec::with_capacity(months.len());
    for (month, goals) in months {
        let totals = summarize_month(month, goals);
        history.push(totals.without_goals());
        if totals.month == key {
            current = Some(totals);
        }
    }

    Some(Totals {
        month: current.unwrap_or_else(|| summarize_month(key, Vec::new())),
        history,
    })
}

/// `summarize`: reached rather than judged, so a month still running reads as "reached so far".
fn summarize_month(month: String, goals: Vec<GoalMonth>) -> MonthTotals {
    let waiting_for_income =
        |goal: &GoalMonth| goal.status == SavingsGoalMonthStatus::InProgress && goal.is_live_target && goal.target <= 0;
    let saved = goals.iter().map(|goal| goal.saved).sum();
    let target = goals.iter().map(|goal| goal.target).sum();
    let status = if goals.is_empty() {
        None
    } else if goals
        .iter()
        .any(|goal| goal.status == SavingsGoalMonthStatus::InProgress)
    {
        Some(SavingsGoalMonthStatus::InProgress)
    } else if reached(saved, target) {
        Some(SavingsGoalMonthStatus::Met)
    } else {
        Some(SavingsGoalMonthStatus::Missed)
    };

    MonthTotals {
        month,
        saved,
        target,
        difference: saved - target,
        met: goals
            .iter()
            .filter(|goal| !waiting_for_income(goal) && reached(goal.saved, goal.target))
            .count(),
        total: goals.len(),
        target_pending: !goals.is_empty() && goals.iter().all(waiting_for_income),
        status,
        goals: Some(goals),
    }
}
