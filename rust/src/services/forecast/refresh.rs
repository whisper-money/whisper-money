//! The forecast's background upkeep (`App\Console\Commands\RefreshForecasts` and
//! `App\Services\Forecast\Refresh\*`), for users with the `Forecast` flag only: everyone else is
//! never read. Each user runs the hourly steps every run, and the weekly ones once a week, in the
//! run where it is Monday 06:00 on their clock: the weekly ones count the suggestions waiting for
//! an answer. A step must be safe to repeat: the command runs every hour and can be retried.

use std::future::Future;

use laravel::db;
use laravel::time::{ToSpan, Weekday};

use crate::models::concerns::{Archivable, SoftDeletes};
use crate::models::{ForecastItem, ForecastMatch, Transaction, User};
use crate::services::automation_rules::EagerLoads;
use crate::services::forecast::matcher::ForecastMatcher;
use crate::services::forecast::{alert_service, audience, snapshots, suggestions};

/// How far back a transaction that pays no occurrence yet is looked at again.
const LOOKBACK_DAYS: i64 = 45;

/// The hour of the user's Monday the weekly steps run in.
const WEEKLY_HOUR: i8 = 6;

/// One piece of the upkeep.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// `FreezeMonthSnapshots`.
    FreezeMonthSnapshots,
    /// `RematchRecentTransactions`.
    RematchRecentTransactions,
    /// `EvaluateForecastAlerts`.
    EvaluateForecastAlerts,
    /// `CountNewSuggestions`.
    CountNewSuggestions,
}

/// The steps every run takes.
pub const HOURLY_STEPS: [Step; 3] = [
    Step::FreezeMonthSnapshots,
    Step::RematchRecentTransactions,
    Step::EvaluateForecastAlerts,
];

/// The steps of the run where it is Monday 06:00 on the user's clock.
pub const WEEKLY_STEPS: [Step; 1] = [Step::CountNewSuggestions];

/// The steps a user runs now: the hourly ones, and the weekly ones on Monday 06:00 on their clock.
#[must_use]
pub fn steps_for(user: &User) -> Vec<Step> {
    let now = user.local_now();
    let weekly = now.weekday() == Weekday::Monday && now.hour() == WEEKLY_HOUR;

    HOURLY_STEPS
        .into_iter()
        .chain(WEEKLY_STEPS.into_iter().filter(|_| weekly))
        .collect()
}

/// Runs one step for one user (`ForecastRefreshStep::run()`).
///
/// # Errors
///
/// Fails when the step does.
pub async fn run(step: Step, user: &User) -> laravel::Result<()> {
    match step {
        Step::FreezeMonthSnapshots => snapshots::freeze_current_month(user).await.map(drop),
        Step::RematchRecentTransactions => rematch_recent_transactions(user).await,
        Step::EvaluateForecastAlerts => alert_service::refresh(user).await,
        Step::CountNewSuggestions => {
            let space_id = user.clone().active_space().await?.id;

            suggestions::refresh(user, space_id).await.map(drop)
        }
    }
}

/// How the run went: the users whose steps all passed, and those with a failed one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    pub refreshed: usize,
    pub failed: usize,
}

/// Runs the steps of every user the flag is on for. One user or step that fails must not hold back
/// the rest. `run_step` is [`run`] unless a test injects a failure.
///
/// # Errors
///
/// Fails when the users can't be read.
pub async fn refresh_all<F, Fut>(run_step: F) -> laravel::Result<Outcome>
where
    F: Fn(Step, User) -> Fut,
    Fut: Future<Output = laravel::Result<()>>,
{
    let mut outcome = Outcome::default();

    for user in audience::users().await? {
        let mut succeeded = true;

        for step in steps_for(&user) {
            if let Err(error) = run_step(step, user.clone()).await {
                succeeded = false;
                laravel::report(error);
            }
        }

        if succeeded {
            outcome.refreshed += 1;
        } else {
            outcome.failed += 1;
        }
    }

    Ok(outcome)
}

/// `RematchRecentTransactions`: tries again to pair the user's recent transactions that pay no
/// forecast occurrence yet: a line created or edited after a payment arrived, or an occurrence
/// freed by a deleted or edited transaction, picks its payment up here.
async fn rematch_recent_transactions(user: &User) -> laravel::Result<()> {
    if !audience::matches_transactions_of(user).await? {
        return Ok(());
    }

    let account_ids = accounts_with_lines(user).await?;
    let since = user.local_today().saturating_sub(LOOKBACK_DAYS.days());
    let mut matcher = ForecastMatcher::default();
    let mut after = None;

    // In id order, in chunks, as PHP's `lazyById()`: which of two payments takes a contested
    // occurrence depends on it. A transaction already paired is skipped by the matcher itself.
    loop {
        let mut filter = Transaction::user_id.eq(user.id)
            & Transaction::account_id.is_in(account_ids.clone())
            & Transaction::transaction_date_within(Some(since), None)
            & Transaction::not_deleted()
            & !db::exists(
                ForecastMatch::query()
                    .filter(db::col("forecast_matches.transaction_id").eq(db::col("transactions.id"))),
            );
        if let Some(after) = after {
            filter &= Transaction::id.gt(after);
        }
        let transactions = EagerLoads::ALL
            .on(Transaction::query().filter(filter))
            .order_by(Transaction::id)
            .limit(1000)
            .get()
            .await?;
        let Some(last) = transactions.last() else {
            return Ok(());
        };
        after = Some(last.id);
        matcher.match_unmatched(&transactions).await?;
    }
}

async fn accounts_with_lines(user: &User) -> laravel::Result<Vec<laravel::str::Uuid>> {
    let items = ForecastItem::query()
        .filter(ForecastItem::user_id.eq(user.id) & ForecastItem::not_deleted() & ForecastItem::not_archived())
        .get()
        .await?;
    let mut ids: Vec<laravel::str::Uuid> = items
        .iter()
        .flat_map(|item| [Some(item.account_id), item.destination_account_id])
        .flatten()
        .collect();
    ids.sort_unstable();
    ids.dedup();

    Ok(ids)
}
