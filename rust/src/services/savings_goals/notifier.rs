//! What the hourly `savings-goals:generate-periods` tells a user about their monthly goals
//! (`App\Services\SavingsGoals\MonthlySavingsGoalNotifier`): a row in the bell for each goal when
//! the month just gone is closed, and one email a month, near its end, listing every goal still
//! short of its target.
//!
//! Each message is claimed on its period before it goes out, so overlapping runs send it once, and
//! released again if it fails (sending it, or later delivering the queued email), so the next run
//! retries it rather than losing it.
//!
//! A partial month (the goal was created in its last days, or archived during it) is left alone,
//! by the rule that keeps it unjudged in the stats. Months, days and hours are the owner's.

use std::collections::HashMap;

use laravel::model::ModelList;
use laravel::notification;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use laravel::time::ToSpan;
use laravel::time::civil::Date;

use crate::jobs::SendMonthlySavingsGoalReminderEmail;
use crate::mail::MonthlySavingsGoalReminderEmail;
use crate::models::concerns::{Archivable, SoftDeletes};
use crate::models::{SavingsGoal, SavingsGoalPeriod, User};
use crate::notifications::MonthlySavingsGoalClosed;
use crate::services::forecast::alert_service::whole_seconds_now;
use crate::services::savings_goals::monthly::{self, CurrentMonth};
use crate::support::dates::year_month;

/// The reminder goes out once this many days of the month are left, today included.
const REMINDER_DAYS_LEFT: i16 = 5;

/// The command runs every hour; the reminder waits for the first run after this hour on the
/// user's own clock rather than landing in their night.
const REMINDER_HOUR: i8 = 7;

/// Which message a period was claimed for.
#[derive(Clone, Copy)]
enum Marker {
    /// `closed_notified_at`: the bell row for the closed month.
    Closed,
    /// `reminder_notified_at`: the month-end reminder.
    Reminder,
}

/// One bell row for the month just gone (`announce`). Older months closed after an outage are not
/// announced: they would arrive as a burst of stale news.
///
/// # Errors
///
/// Fails when the period can't be read or claimed, the stats can't be read, or the row can't be
/// written; the claim is then given back. Also fails, the claim given back, when the goal's owner
/// is gone, as PHP's `notify()` on a missing owner does.
pub async fn announce(goal: &SavingsGoal) -> laravel::Result<()> {
    let month = goal.owner_today().first_of_month().saturating_sub(1.month());
    if goal.is_partial_month(month) {
        return Ok(());
    }

    let period = SavingsGoalPeriod::query()
        .filter(
            SavingsGoalPeriod::savings_goal_id.eq(goal.id)
                & SavingsGoalPeriod::month.eq(month)
                & SavingsGoalPeriod::closed_at.is_not_null()
                & SavingsGoalPeriod::closed_notified_at.is_null(),
        )
        .first()
        .await?;
    let Some(period) = period else {
        return Ok(());
    };
    if !claim(period.id, Marker::Closed).await? {
        return Ok(());
    }

    if let Err(error) = ring(goal, month).await {
        release(&[period.id], Marker::Closed).await?;

        return Err(error);
    }

    Ok(())
}

async fn ring(goal: &SavingsGoal, month: Date) -> laravel::Result<()> {
    if goal.user.is_deleted() {
        return Err(laravel::Error::msg("the goal's owner no longer exists"));
    }

    let stats = monthly::for_goal(goal).await?;
    let key = year_month(month);
    let entry = stats
        .history
        .into_iter()
        .find(|entry| entry.month == key)
        .ok_or_else(|| laravel::Error::msg(format!("no stats for {key}")))?;

    notification::to(&*goal.user)
        .send(MonthlySavingsGoalClosed::new(goal, entry, stats.streak))
        .await
}

/// In the last days of the month, one email listing every goal of the user that is still short of
/// its target (`remind`). A goal already reminded this month is left out, so a run after a partial
/// failure only sends what is missing.
///
/// # Errors
///
/// Fails when the goals, their periods or stats can't be read, a period can't be claimed, or the
/// email can't be queued; the claims are then given back.
pub async fn remind(user: &User) -> laravel::Result<()> {
    let today = user.local_today();
    if !in_reminder_window(today, user.local_now().hour()) || !user.can_receive_emails().await? {
        return Ok(());
    }

    let mut claimed = Vec::new();
    for goal in goals_behind(user, today).await? {
        if claim(goal.period_id, Marker::Reminder).await? {
            claimed.push(goal);
        }
    }
    if claimed.is_empty() {
        return Ok(());
    }

    let period_ids: Vec<Uuid> = claimed.iter().map(|goal| goal.period_id).collect();
    let queued = SendMonthlySavingsGoalReminderEmail {
        to_email: user.email.clone(),
        to_name: user.name.clone(),
        email: MonthlySavingsGoalReminderEmail {
            locale: user.preferred_locale().to_owned(),
            user_name: user.name.clone(),
            month: year_month(today),
            goals: claimed.into_iter().map(|goal| (goal.name, goal.percent)).collect(),
            days_left: i64::from(today.last_of_month().day() - today.day()) + 1,
            period_ids: period_ids.clone(),
        },
    }
    .dispatch()
    .await;

    if let Err(error) = queued {
        release(&period_ids, Marker::Reminder).await?;

        return Err(error);
    }

    Ok(())
}

/// Gives the reminder's claims back so the next run tries again: what the email does when its
/// queued delivery gives up (`release($periodIds, 'reminder_notified_at')`).
///
/// # Errors
///
/// Fails when the periods can't be written.
pub async fn release_reminders(period_ids: &[Uuid]) -> laravel::Result<()> {
    release(period_ids, Marker::Reminder).await
}

async fn release(period_ids: &[Uuid], marker: Marker) -> laravel::Result<()> {
    let periods = SavingsGoalPeriod::query().filter(SavingsGoalPeriod::id.is_in(period_ids.to_vec()));
    let now = Some(whole_seconds_now());
    match marker {
        Marker::Closed => {
            periods
                .update()
                .closed_notified_at(None::<Timestamp>)
                .updated_at(now)
                .await?
        }
        Marker::Reminder => {
            periods
                .update()
                .reminder_notified_at(None::<Timestamp>)
                .updated_at(now)
                .await?
        }
    };

    Ok(())
}

/// Takes `marker` on the period, atomically, so overlapping runs send once.
async fn claim(period_id: Uuid, marker: Marker) -> laravel::Result<bool> {
    let now = Some(whole_seconds_now());
    let claimed = match marker {
        Marker::Closed => {
            SavingsGoalPeriod::query()
                .filter(SavingsGoalPeriod::id.eq(period_id) & SavingsGoalPeriod::closed_notified_at.is_null())
                .update()
                .closed_notified_at(now)
                .updated_at(now)
                .await?
        }
        Marker::Reminder => {
            SavingsGoalPeriod::query()
                .filter(SavingsGoalPeriod::id.eq(period_id) & SavingsGoalPeriod::reminder_notified_at.is_null())
                .update()
                .reminder_notified_at(now)
                .updated_at(now)
                .await?
        }
    };

    Ok(claimed == 1)
}

/// A goal the reminder lists.
struct Behind {
    period_id: Uuid,
    name: String,
    percent: i64,
}

/// The running goals that want the reminder, are judged this month, and are still short of a
/// target above 0, with how far along each one is (`goalsBehind`).
async fn goals_behind(user: &User, today: Date) -> laravel::Result<Vec<Behind>> {
    let mut goals = SavingsGoal::query()
        .filter(
            SavingsGoal::user_id.eq(user.id)
                & SavingsGoal::monthly()
                & SavingsGoal::not_archived()
                & SavingsGoal::not_deleted()
                & SavingsGoal::notify_on_month_end_reminder.eq(true),
        )
        .order_by(SavingsGoal::id)
        .get()
        .await?;
    goals.load(SavingsGoal::user).await?;
    goals.retain(|goal| !goal.is_partial_month(today));

    let ids: Vec<Uuid> = goals.iter().map(|goal| goal.id).collect();
    let mut periods: HashMap<Uuid, Uuid> = HashMap::new();
    if !ids.is_empty() {
        for period in SavingsGoalPeriod::query()
            .filter(
                SavingsGoalPeriod::savings_goal_id.is_in(ids)
                    & SavingsGoalPeriod::month.eq(today.first_of_month())
                    & SavingsGoalPeriod::reminder_notified_at.is_null(),
            )
            .get()
            .await?
        {
            periods.insert(period.savings_goal_id, period.id);
        }
    }
    // The command runs hourly through the window: once every goal was reminded, the stats are not
    // worth reading again.
    goals.retain(|goal| periods.contains_key(&goal.id));
    if goals.is_empty() {
        return Ok(Vec::new());
    }

    let stats = monthly::for_goals(&goals).await?;

    Ok(goals
        .into_iter()
        .filter_map(|goal| {
            let current = stats
                .get(&goal.id)?
                .current
                .as_ref()
                .filter(|current| is_behind(current))?;

            Some(Behind {
                period_id: periods[&goal.id],
                percent: percent_of(current.entry.saved, current.entry.target),
                name: goal.name,
            })
        })
        .collect())
}

/// A target of nothing is already met, even when no income came in yet.
fn is_behind(current: &CurrentMonth) -> bool {
    current.entry.target > 0 && current.entry.saved < current.entry.target
}

/// How far along the month is, in whole percent: rounded down and kept below 100, so a goal a cent
/// short never reads as done.
fn percent_of(saved: i64, target: i64) -> i64 {
    (saved * 100 / target).clamp(0, 99)
}

/// From the morning of the day [`REMINDER_DAYS_LEFT`] days before the month's end, on the user's
/// clock.
fn in_reminder_window(today: Date, local_hour: i8) -> bool {
    let window_start = today.last_of_month().saturating_sub((REMINDER_DAYS_LEFT - 1).days());

    today >= window_start && local_hour >= REMINDER_HOUR
}
