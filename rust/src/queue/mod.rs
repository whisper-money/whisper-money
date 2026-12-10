//! The queue as the PHP app runs it in production: the `database` connection over its `jobs` and
//! `failed_jobs` tables ([`php_database`]), the queues its workers read, and the job middleware its
//! jobs use ([`middleware`]). See "Queue and scheduler" in `rust/README.md`.

pub mod middleware;
pub mod php_database;

/// The queues of `docker/supervisor/supervisord.conf`, each read by its own worker. A job that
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

/// How many attempts PHP's worker gives a job that doesn't declare `$tries`: its `--tries`. Rust's
/// worker takes no such option, so a ported job without `$tries` declares
/// `#[job(tries = …)]` with this value for the queue it runs on.
#[must_use]
pub const fn worker_tries(queue: &str) -> u32 {
    match queue.as_bytes() {
        b"emails" => 5,
        b"cards" => 1,
        _ => 3,
    }
}
