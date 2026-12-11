//! `App\Services\Achievements\Evaluator` and `Unlock`: reads a user's history and says which
//! medals it contains, and when. Nothing here writes; the awarder decides what is new.
//!
//! A milestone is looked for across the whole history and dated to the month it happened; a
//! streak only counts months from `achievements.streaks_from` on.

use laravel::time::civil::Date;
use laravel::time::tz;

use super::catalog::{self, Ladder};
use super::history::{self, History};
use crate::config::achievements::Achievements;
use crate::models::User;
use crate::support::money::php_round_to;

/// The largest rate the `percent` column, `decimal(8, 2)`, holds.
const MAX_PERCENT: f64 = 999_999.99;

/// A medal found in a history: the month it happened and the figure that earned it. Which
/// constructor built it decides the column the figure lands in.
#[derive(Clone, Debug, PartialEq)]
pub struct Unlock {
    pub month: String,
    pub value: Option<i64>,
    pub percent: Option<f64>,
    pub currency: Option<String>,
    on: Option<String>,
}

impl Unlock {
    fn new(month: &str) -> Self {
        Self {
            month: month.to_owned(),
            value: None,
            percent: None,
            currency: None,
            on: None,
        }
    }

    /// `amount` in the minor units of `currency`.
    #[must_use]
    pub fn money(month: &str, amount: i64, currency: &str) -> Self {
        Self {
            value: Some(amount),
            currency: Some(currency.to_owned()),
            ..Self::new(month)
        }
    }

    /// A count of transactions, or of months in a row.
    #[must_use]
    pub fn count(month: &str, count: i64) -> Self {
        Self {
            value: Some(count),
            ..Self::new(month)
        }
    }

    /// A run of days or weeks visiting, dated to the day itself.
    #[must_use]
    pub fn run(date: &str, length: i64) -> Self {
        Self {
            value: Some(length),
            on: Some(date.to_owned()),
            ..Self::new(&date[..7])
        }
    }

    /// A rate, bounded by what the column holds.
    #[must_use]
    pub fn rate(month: &str, percent: f64) -> Self {
        Self {
            percent: Some(percent.clamp(-MAX_PERCENT, MAX_PERCENT)),
            ..Self::new(month)
        }
    }

    /// Something that happened, with no figure to it.
    #[must_use]
    pub fn event(month: &str) -> Self {
        Self::new(month)
    }

    /// The day the row is dated: the run's own day, else the first of the month.
    #[must_use]
    pub fn achieved_on(&self) -> String {
        self.on.clone().unwrap_or_else(|| format!("{}-01", self.month))
    }
}

/// What a history holds, keyed by medal key, in the order PHP's `array_merge` builds it.
pub type Unlocks = Vec<(String, Unlock)>;

fn put(unlocks: &mut Unlocks, key: String, unlock: Unlock) {
    match unlocks.iter_mut().find(|(known, _)| *known == key) {
        Some(entry) => entry.1 = unlock,
        None => unlocks.push((key, unlock)),
    }
}

fn has(unlocks: &Unlocks, key: &str) -> bool {
    unlocks.iter().any(|(known, _)| known == key)
}

/// Every medal the user's history holds (`for()`). Visits need no history: somebody who has
/// recorded nothing yet is still showing up.
///
/// # Errors
///
/// Fails when the history can't be read or its money can't be converted.
pub async fn evaluate(user: &User) -> laravel::Result<Unlocks> {
    let history = history::build(user).await?;
    let streaks_from = Achievements::current().await?.streaks_from;

    Ok(read(user, &history, &streaks_from))
}

/// The medals in a history already read, with the user's visit runs first.
#[must_use]
pub fn read(user: &User, history: &History, streaks_from: &str) -> Unlocks {
    let mut unlocks = visit_runs(user);

    if history.is_empty() {
        return unlocks;
    }

    for (key, unlock) in [
        transactions(history),
        categorized(history),
        hygiene(history),
        money(history),
        savings_rate(history),
        safety(history),
        streaks(history, streaks_from),
        momentum(history),
    ]
    .into_iter()
    .flatten()
    {
        put(&mut unlocks, key, unlock);
    }

    unlocks
}

fn transactions(history: &History) -> Unlocks {
    let mut unlocks = Vec::new();
    let mut total = 0;
    let running: Vec<(String, f64)> = history
        .transactions
        .iter()
        .map(|(month, count)| {
            total += count;
            #[allow(clippy::cast_precision_loss, reason = "a count")]
            (month.clone(), total as f64)
        })
        .collect();

    if let Some(month) = first_month_with(history.transactions.iter()) {
        put(&mut unlocks, "transactions.1".to_owned(), Unlock::event(&month));
    }

    for tier in catalog::tiers("transactions").into_iter().skip(1) {
        let key = format!("transactions.{tier}");
        #[allow(clippy::cast_precision_loss, reason = "a catalog threshold")]
        if let Some((month, value)) = first_crossing(&running, catalog::threshold(&key) as f64) {
            #[allow(clippy::cast_possible_truncation, reason = "a count")]
            put(&mut unlocks, key, Unlock::count(&month, value as i64));
        }
    }

    unlocks
}

/// Closed months in a row with nothing left uncategorized; an empty month breaks the run.
fn categorized(history: &History) -> Unlocks {
    run_track(
        "categorized",
        history.transactions.iter().map(|(month, count)| {
            let clean = *count > 0 && history.uncategorized.get(month).copied().unwrap_or(0) == 0;
            (month.clone(), clean)
        }),
    )
}

/// Counts months in a row where `kept` holds, unlocking each rung of `track` the first time the
/// run reaches its threshold.
fn run_track(track: &str, months: impl Iterator<Item = (String, bool)>) -> Unlocks {
    let mut unlocks = Vec::new();
    let tiers = catalog::tiers(track);
    let mut run = 0;

    for (month, kept) in months {
        run = if kept { run + 1 } else { 0 };

        for tier in &tiers {
            let key = format!("{track}.{tier}");
            if !has(&unlocks, &key) && run >= catalog::threshold(&key) {
                put(&mut unlocks, key, Unlock::count(&month, run));
            }
        }
    }

    unlocks
}

fn hygiene(history: &History) -> Unlocks {
    let events = &history.events;
    let mut unlocks: Unlocks = [
        ("hygiene.1", first_month_with(history.transactions.iter())),
        ("hygiene.2", events.first_bank.clone()),
        ("hygiene.3", events.three_accounts.clone()),
        ("hygiene.4", events.first_rule.clone()),
        ("hygiene.5", events.first_budget.clone()),
    ]
    .into_iter()
    .filter_map(|(key, month)| Some((key.to_owned(), Unlock::event(&month?))))
    .collect();

    if let (Some(month), Some(amount)) = (&events.goal_reached, history.goal_reached_amount) {
        put(
            &mut unlocks,
            "hygiene.6".to_owned(),
            Unlock::money(month, amount, &history.currency),
        );
    }

    unlocks
}

#[allow(clippy::cast_precision_loss, reason = "minor units fit an f64")]
fn money(history: &History) -> Unlocks {
    let as_f64 = |series: Vec<(String, i64)>| -> Vec<(String, f64)> {
        series.into_iter().map(|(month, value)| (month, value as f64)).collect()
    };
    let savings = history.series(|month| month.savings);
    let net_worth: Vec<(String, i64)> = history
        .net_worth
        .iter()
        .map(|(month, value)| (month.clone(), *value))
        .collect();

    [
        ladder(history, "monthly_saving", Ladder::Monthly, &as_f64(savings.clone())),
        ladder(
            history,
            "monthly_investing",
            Ladder::Monthly,
            &as_f64(history.series(|month| month.investments)),
        ),
        ladder(
            history,
            "yearly_saving",
            Ladder::Yearly,
            &as_f64(running_years(&savings)),
        ),
        ladder(history, "net_worth", Ladder::NetWorth, &as_f64(net_worth)),
    ]
    .concat()
}

fn ladder(history: &History, track: &str, ladder: Ladder, series: &[(String, f64)]) -> Unlocks {
    catalog::rungs(ladder, &history.currency)
        .into_iter()
        .enumerate()
        .filter_map(|(index, threshold)| {
            #[allow(clippy::cast_precision_loss, reason = "minor units fit an f64")]
            let (month, value) = first_crossing(series, threshold as f64)?;
            #[allow(clippy::cast_possible_truncation, reason = "minor units")]
            let unlock = Unlock::money(&month, value as i64, &history.currency);

            Some((format!("{track}.{}", index + 1), unlock))
        })
        .collect()
}

/// The series as a running total that restarts every January (`runningYears`).
fn running_years(series: &[(String, i64)]) -> Vec<(String, i64)> {
    let (mut total, mut year) = (0, "");

    series
        .iter()
        .map(|(month, value)| {
            let this_year = &month[..4];
            total = if this_year == year { total + value } else { *value };
            year = this_year;
            (month.clone(), total)
        })
        .collect()
}

fn savings_rate(history: &History) -> Unlocks {
    let rates = history.series(|month| month.savings_rate);

    catalog::tiers("savings_rate")
        .into_iter()
        .filter_map(|tier| {
            let key = format!("savings_rate.{tier}");
            #[allow(clippy::cast_precision_loss, reason = "a catalog threshold")]
            let (month, value) = first_crossing(&rates, catalog::threshold(&key) as f64)?;

            Some((key, Unlock::rate(&month, value)))
        })
        .collect()
}

fn safety(history: &History) -> Unlocks {
    let mut unlocks = Vec::new();

    if let Some(month) = &history.events.loan_paid_off {
        put(&mut unlocks, "safety.1".to_owned(), Unlock::event(month));
    }

    for tier in catalog::tiers("safety").into_iter().skip(1) {
        let key = format!("safety.{tier}");
        if let Some((month, value)) = first_month_covering(history, catalog::threshold(&key)) {
            put(&mut unlocks, key, Unlock::money(&month, value, &history.currency));
        }
    }

    unlocks
}

/// The first month whose liquid balance covered `months` months of the average spending of the
/// six months before it (`firstMonthCovering`).
#[allow(clippy::cast_precision_loss, reason = "minor units fit an f64")]
fn first_month_covering(history: &History, months: i64) -> Option<(String, i64)> {
    let expenses: Vec<f64> = history.months.values().map(|month| month.expense as f64).collect();

    history.months.keys().enumerate().find_map(|(index, month)| {
        let average = average_of_previous(&expenses, index, 6);
        let liquid = history.liquid.get(month).copied().unwrap_or(0);

        (average > 0.0 && liquid as f64 >= average * months as f64).then(|| (month.clone(), liquid))
    })
}

/// Months in a row in the black, counted from `streaks_from` on.
fn streaks(history: &History, streaks_from: &str) -> Unlocks {
    run_track(
        "streaks",
        history
            .series(|month| month.net)
            .into_iter()
            .filter(|(month, _)| month.as_str() >= streaks_from)
            .map(|(month, net)| (month, net > 0)),
    )
}

/// The visit medals the longest runs have passed, dated to the last visit (`visitRuns`). Public
/// because they read two columns rather than a history, so a visit can settle them.
#[must_use]
pub fn visit_runs(user: &User) -> Unlocks {
    let on = user
        .last_active_at
        .map(|at| at.to_zoned_datetime(tz::TimeZone::UTC).date());

    [
        visit_run("visits", i64::from(user.longest_visit_streak), on),
        visit_run("visit_weeks", i64::from(user.longest_visit_week_streak), on),
    ]
    .concat()
}

fn visit_run(track: &str, best: i64, on: Option<Date>) -> Unlocks {
    let Some(on) = on.filter(|_| best >= 1) else {
        return Vec::new();
    };
    let on = on.to_string();

    catalog::tiers(track)
        .into_iter()
        .map(|tier| format!("{track}.{tier}"))
        .filter(|key| best >= catalog::threshold(key))
        .map(|key| (key, Unlock::run(&on, best)))
        .collect()
}

/// A month that saved more than the six before it averaged, and a year that moved net worth by a
/// tenth.
#[allow(clippy::cast_precision_loss, reason = "minor units fit an f64")]
fn momentum(history: &History) -> Unlocks {
    let mut unlocks = Vec::new();
    let savings = history.series(|month| month.savings);
    let values: Vec<f64> = savings.iter().map(|(_, value)| *value as f64).collect();

    for (index, (month, value)) in savings.iter().enumerate() {
        let average = average_of_previous(&values, index, 6);
        if average > 0.0 && (*value as f64) > average {
            put(
                &mut unlocks,
                "momentum.1".to_owned(),
                Unlock::money(month, *value, &history.currency),
            );
            break;
        }
    }

    if let Some((month, growth)) = first_year_of_growth(history, catalog::threshold("momentum.2") as f64) {
        put(&mut unlocks, "momentum.2".to_owned(), Unlock::rate(&month, growth));
    }

    unlocks
}

#[allow(clippy::cast_precision_loss, reason = "minor units fit an f64")]
fn first_year_of_growth(history: &History, percent: f64) -> Option<(String, f64)> {
    let months = history.month_keys();

    months.iter().enumerate().find_map(|(index, month)| {
        let year_ago = *history.net_worth.get(months.get(index.checked_sub(12)?)?)?;
        if year_ago <= 0 {
            return None;
        }
        let now = history.net_worth.get(month).copied().unwrap_or(0);
        let growth = php_round_to((now - year_ago) as f64 / year_ago as f64 * 100.0, 2);

        (growth >= percent).then(|| (month.clone(), growth))
    })
}

/// The average of the `window` months before `index`; zero until there are that many.
#[allow(clippy::cast_precision_loss, reason = "a small window")]
fn average_of_previous(series: &[f64], index: usize, window: usize) -> f64 {
    if index < window {
        return 0.0;
    }

    series[index - window..index].iter().sum::<f64>() / window as f64
}

fn first_crossing<T: Copy + PartialOrd>(series: &[(String, T)], threshold: T) -> Option<(String, T)> {
    series
        .iter()
        .find(|(_, value)| *value >= threshold)
        .map(|(month, value)| (month.clone(), *value))
}

fn first_month_with<'a>(mut series: impl Iterator<Item = (&'a String, &'a i64)>) -> Option<String> {
    series.find(|(_, count)| **count > 0).map(|(month, _)| month.clone())
}
