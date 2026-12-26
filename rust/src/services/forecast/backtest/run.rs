//! What `forecast:backtest` does besides printing: the read-only guard, and measuring each space of
//! the cohort.

use std::collections::BTreeMap;
use std::future::Future;

use laravel::db;
use laravel::str::Uuid;

use crate::models::User;
use crate::services::forecast::backtest::cohort::Cohort;
use crate::services::forecast::backtest::observer::{self, Cutoffs};
use crate::services::forecast::backtest::report::Report;
use crate::services::forecast::backtest::{Observation, WriteRefused};
use crate::services::forecast::calendar::month_start;
use crate::services::forecast::plan::space_ids;

/// Words that only a statement that writes or locks carries.
const WRITES: [&str; 14] = [
    "insert", "update", "delete", "replace", "merge", "alter", "drop", "truncate", "create", "grant", "revoke", "lock",
    "outfile", "dumpfile",
];

/// What a run measured, before anything is printed.
pub struct Outcome {
    pub eligible: String,
    pub cutoffs: String,
    /// With fewer eligible users than `--min-users`, only the counts are printed.
    pub too_few: bool,
    pub report: Report,
    pub spaces: usize,
    /// How many spaces failed, by the class of the error: its message could carry a user's data.
    pub failures: BTreeMap<String, usize>,
}

/// The options of the command, with their defaults.
pub struct Options {
    pub cutoffs: i32,
    pub min_categorised: f64,
    pub min_users: usize,
}

/// Builds the cohort and observes each of its spaces with `observe`. A refused write stops the
/// run; any other failure is counted by class.
///
/// # Errors
///
/// Fails when the cohort can't be read, or when a statement that is not a read was stopped.
pub async fn measure<F, Fut>(options: &Options, observe: F) -> laravel::Result<Outcome>
where
    F: Fn(User, Uuid, Cutoffs, laravel::time::civil::Date) -> Fut,
    Fut: Future<Output = laravel::Result<Vec<Observation>>>,
{
    Run::start(options).await?.observe_each(observe, || {}).await
}

/// A run whose cohort is chosen, with its users still to observe.
pub struct Run {
    pub outcome: Outcome,
    pub users: Vec<User>,
    cutoffs: Cutoffs,
    actuals_end: laravel::time::civil::Date,
}

impl Run {
    /// Builds the cohort and the counts printed before anything is measured.
    ///
    /// # Errors
    ///
    /// Fails when the cohort can't be read.
    pub async fn start(options: &Options) -> laravel::Result<Self> {
        let today = laravel::now().date();
        let actuals_end = month_start(today, 0).yesterday().unwrap_or(today);
        let cutoffs = observer::cutoffs(today, options.cutoffs.max(1));
        let first = cutoffs.keys().next().copied().unwrap_or(today);
        let cohort = Cohort::select(today, options.min_categorised / 100.0, first).await?;

        let outcome = Outcome {
            eligible: format!(
                "Eligible users: {} ({} active and well kept; left out: {} who already set up a forecast, {} with a budget created after the first cut-off)",
                cohort.users.len(),
                cohort.active,
                cohort.with_forecast,
                cohort.with_later_budgets
            ),
            cutoffs: format!(
                "Cut-offs: {}, from {} to {}; actuals up to {}",
                cutoffs.len(),
                first,
                cutoffs.keys().next_back().copied().unwrap_or(first),
                actuals_end
            ),
            too_few: cohort.users.len() < options.min_users.max(1),
            report: Report::default(),
            spaces: 0,
            failures: BTreeMap::new(),
        };

        Ok(Self {
            outcome,
            users: cohort.users,
            cutoffs,
            actuals_end,
        })
    }

    /// Observes each space of each user with `observe`, calling `advanced` after each user. Nothing
    /// is observed when the cohort is too small.
    ///
    /// # Errors
    ///
    /// Fails when a statement that is not a read was stopped.
    pub async fn observe_each<F, Fut>(self, observe: F, mut advanced: impl FnMut()) -> laravel::Result<Outcome>
    where
        F: Fn(User, Uuid, Cutoffs, laravel::time::civil::Date) -> Fut,
        Fut: Future<Output = laravel::Result<Vec<Observation>>>,
    {
        let mut outcome = self.outcome;
        if outcome.too_few {
            return Ok(outcome);
        }

        for user in self.users {
            for space_id in space_ids(user.id).await? {
                outcome.spaces += 1;
                match observe(user.clone(), space_id, self.cutoffs.clone(), self.actuals_end).await {
                    Ok(observations) => outcome.report.add(observations),
                    Err(error) if error.is::<WriteRefused>() => return Err(error),
                    Err(error) => {
                        let class = error.type_name().rsplit("::").next().unwrap_or_default().to_owned();
                        *outcome.failures.entry(class).or_default() += 1;
                    }
                }
            }
            advanced();
        }

        Ok(outcome)
    }
}

/// What the run keeps in memory: the queue and the mail are faked for as long as it is held, so
/// nothing a service queues or sends leaves the process.
pub struct InMemory {
    _queue: laravel::queue::QueueFake,
    _mail: laravel::mail::MailFake,
}

/// Makes sure nothing is written: a statement that is not a read is stopped before it runs, and
/// the queue and mail stay in memory while the result is held.
///
/// The statement check is a tripwire on top of the read-only credentials, which are the real
/// guarantee. PHP also swaps the cache for an in-memory store, which can't be done here at runtime:
/// nothing the backtest runs may touch the cache (`forecast_backtest.rs` runs it over a broken one).
pub fn read_only() -> InMemory {
    db::manager().before_executing(|query| {
        let sql = query
            .sql
            .trim_start()
            .trim_start_matches('(')
            .trim_start()
            .to_lowercase();
        let reads = ["select", "with", "show", "describe", "explain"].iter().any(|verb| {
            sql.strip_prefix(verb)
                .is_some_and(|rest| !rest.starts_with(|c: char| c.is_alphanumeric() || c == '_'))
        });
        let words = sql.split(|c: char| !c.is_alphanumeric() && c != '_');
        let writes = words.clone().any(|word| WRITES.contains(&word));

        if !reads || writes {
            return Err(WriteRefused::for_statement(&query.sql).into());
        }

        Ok(())
    });

    InMemory {
        _queue: laravel::queue::fake(),
        _mail: laravel::mail::fake(),
    }
}
