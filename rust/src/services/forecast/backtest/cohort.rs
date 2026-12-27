//! `BacktestCohort`: the users the forecast backtest learns from, the active, well-kept ones. A
//! user qualifies with transactions in each of the 6 complete months before today, at least 60 of
//! them in the last 3 complete months, and most of that recent money (by absolute amount) in a
//! category.
//!
//! A user who already set up a forecast (lines, adjustments or one-offs) is left out: what they
//! entered by hand is known today, not at the cut-offs, so it would leak the future into the
//! past. So is a user with a budget created after the first cut-off, since a budget replaces its
//! category's median in the estimate.

use std::collections::HashSet;

use laravel::db::{self, FromRow};
use laravel::str::Uuid;
use laravel::time::civil::Date;

use crate::models::User;
use crate::models::concerns::SoftDeletes;
use crate::services::forecast::calendar::month_start;

const HISTORY_MONTHS: i32 = 6;
const RECENT_MONTHS: i32 = 3;
const RECENT_TRANSACTIONS: i64 = 60;

/// The eligible users and how many were left out, and why.
#[derive(Default)]
pub struct Cohort {
    pub active: usize,
    pub with_forecast: usize,
    pub with_later_budgets: usize,
    pub users: Vec<User>,
}

#[derive(FromRow)]
struct Owner {
    user_id: Uuid,
}

impl Cohort {
    /// `today` is the day the backtest runs; `min_categorised_share` is between 0 and 1;
    /// `first_cutoff` is the earliest day a forecast is built at.
    ///
    /// # Errors
    ///
    /// Fails when the users can't be read.
    pub async fn select(today: Date, min_categorised_share: f64, first_cutoff: Date) -> laravel::Result<Self> {
        let live: HashSet<Uuid> = User::query()
            .filter(User::not_deleted())
            .pluck(User::id)
            .await?
            .into_iter()
            .collect();
        let active: Vec<Uuid> = active_user_ids(today, min_categorised_share)
            .await?
            .into_iter()
            .filter(|id| live.contains(id))
            .collect();
        let with_forecast: HashSet<Uuid> = users_with_forecast_data().await?;
        let with_budgets = users_with_budgets_since(first_cutoff).await?;
        let with_forecast_count = active.iter().filter(|id| with_forecast.contains(id)).count();
        let with_later_budgets = active
            .iter()
            .filter(|id| with_budgets.contains(id) && !with_forecast.contains(id))
            .count();
        let eligible: Vec<Uuid> = active
            .iter()
            .copied()
            .filter(|id| !with_forecast.contains(id) && !with_budgets.contains(id))
            .collect();
        let users = User::query()
            .filter(User::id.is_in(eligible) & User::not_deleted())
            .order_by(User::id)
            .get()
            .await?;

        Ok(Self {
            active: active.len(),
            with_forecast: with_forecast_count,
            with_later_budgets,
            users,
        })
    }
}

async fn active_user_ids(today: Date, min_categorised_share: f64) -> laravel::Result<Vec<Uuid>> {
    let history_start = month_start(today, -HISTORY_MONTHS);
    let recent_start = month_start(today, -RECENT_MONTHS);
    let end = month_start(today, 0);
    let rows: Vec<Owner> = db::query!(
        "SELECT user_id FROM transactions
         WHERE deleted_at IS NULL AND transaction_date >= {history_start} AND transaction_date < {end}
         GROUP BY user_id
         HAVING count(distinct substr(transaction_date, 1, 7)) = {HISTORY_MONTHS}
            AND sum(case when transaction_date >= {recent_start} then 1 else 0 end) >= {RECENT_TRANSACTIONS}
            AND sum(case when transaction_date >= {recent_start} and category_id is not null then abs(amount) else 0 end)
                >= {min_categorised_share} * sum(case when transaction_date >= {recent_start} then abs(amount) else 0 end)"
    )
    .select_as()
    .await?;

    Ok(rows.into_iter().map(|row| row.user_id).collect())
}

/// Users with a forecast line, an estimate adjustment or a transaction marked a one-off.
async fn users_with_forecast_data() -> laravel::Result<HashSet<Uuid>> {
    let rows: Vec<Owner> = db::query!(
        "SELECT DISTINCT user_id FROM forecast_items WHERE deleted_at IS NULL
         UNION SELECT DISTINCT user_id FROM forecast_estimate_adjustments
         UNION SELECT DISTINCT user_id FROM transactions
               WHERE deleted_at IS NULL AND id IN (SELECT transaction_id FROM forecast_excluded_transactions)"
    )
    .select_as()
    .await?;

    Ok(rows.into_iter().map(|row| row.user_id).collect())
}

async fn users_with_budgets_since(day: Date) -> laravel::Result<HashSet<Uuid>> {
    let rows: Vec<Owner> =
        db::query!("SELECT DISTINCT user_id FROM budgets WHERE deleted_at IS NULL AND created_at >= {day}")
            .select_as()
            .await?;

    Ok(rows.into_iter().map(|row| row.user_id).collect())
}
