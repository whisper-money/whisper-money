//! The queue: the `database` connection over the `jobs` and `failed_jobs` tables
//! ([`database_queue`]), the queues the workers read, and the job middleware the jobs use
//! ([`middleware`]). See "Queue and scheduler" in `rust/README.md`.

pub mod database_queue;
pub mod middleware;

/// The queues of `docker/rust/supervisord.conf`, each read by its own worker. A job that
/// doesn't name one joins [`DEFAULT`].
pub const DEFAULT: &str = "default";
/// Budget backfills (`AssignHistoricalTransactionsToBudget::QUEUE`), read before [`DEFAULT`].
pub const BUDGETS: &str = "budgets";
/// Mail and the jobs that send it, behind the [`middleware::rate_limited_emails`] limit.
pub const EMAILS: &str = "emails";
/// The monthly-summary share cards (`WarmMonthlySummaryCardsJob`).
pub const CARDS: &str = "cards";
/// AI categorization (`ai_categorization.queue`).
pub const AI: &str = "ai";

/// How many tries a job on `queue` should have, unless it has a reason for another number. The
/// worker has no default to give it: each job or queued listener declares `#[job(tries = …)]` with
/// this value, and one that declares none gets a single attempt.
#[must_use]
pub fn worker_tries(queue: &str) -> u32 {
    match queue {
        EMAILS => 5,
        CARDS => 1,
        _ => 3,
    }
}
