//! The `database` queue connection over the PHP app's `jobs` and `failed_jobs` tables.
//!
//! The framework's own `database` driver expects its own tables (timestamps where PHP keeps Unix
//! seconds, `job_id` and `error` where PHP has `uuid` and `exception`), and the schema stays PHP's
//! until the cutover. This driver keeps PHP's shape: `available_at`, `reserved_at` and `created_at`
//! in Unix seconds, a reservation that lapses after `retry_after` (PHP's `DB_QUEUE_RETRY_AFTER`), and
//! a failed job recorded as PHP's `database-uuids` provider records it, so `failed_jobs` reads the
//! same whichever backend wrote the row.
//!
//! A row PHP queued holds a PHP-serialized job the Rust worker can't run. The worker fails it with
//! [`PHP_JOB_FAILURE`] in `failed_jobs.exception`, rather than dropping it: drain PHP's queue before the
//! cutover ("Queue cutover" in `rust/README.md`).

use std::time::Duration;

use laravel::db::{self, Builder, Expr, Values, col, values};
use laravel::queue::{Driver, Failed, QueueSizes, Reservation, ReservedJob};
use serde_json::Value;

use crate::services::error_tracking::without_scope;

/// The start of `failed_jobs.exception` for a job PHP queued, which the Rust worker can't run.
pub const PHP_JOB_FAILURE: &str = "Queued by the PHP app";

/// Where a `database` connection keeps its jobs, as `config/queue.php` reads it.
#[derive(Debug, Clone)]
pub struct Settings {
    /// The database connection (`DB_QUEUE_CONNECTION`), or `None` for the default one.
    pub connection: Option<String>,
    /// `DB_QUEUE_TABLE`, `jobs` by default.
    pub table: String,
    /// `DB_QUEUE_PREFIX`: what every queue's name starts with in the tables, nothing by default. A
    /// process that shares PHP's database has one, so neither backend's workers read the other's jobs.
    pub prefix: String,
    /// `DB_QUEUE_RETRY_AFTER`: how long a reservation holds without being renewed.
    pub retry_after: Duration,
    /// The table of `queue.failed`, `failed_jobs`.
    pub failed_table: String,
}

/// The driver of one `database` connection.
pub struct PhpDatabaseQueue {
    /// The connection's name, which `failed_jobs.connection` records.
    pub name: String,
    pub settings: Settings,
}

impl PhpDatabaseQueue {
    fn jobs(&self) -> Builder {
        db::table(self.settings.table.as_str()).when_some(self.settings.connection.clone(), Builder::connection)
    }

    fn failed_jobs(&self) -> Builder {
        db::table(self.settings.failed_table.as_str()).when_some(self.settings.connection.clone(), Builder::connection)
    }

    /// `queue`'s name in the tables.
    fn stored_name(&self, queue: &str) -> String {
        format!("{}{queue}", self.settings.prefix)
    }

    /// The jobs of `queue`.
    fn jobs_on(&self, queue: &str) -> Builder {
        self.jobs().filter(col("queue").eq(self.stored_name(queue)))
    }

    /// A job a worker may take at `now`: due and unreserved, or reserved longer ago than
    /// `retry_after`, as `DatabaseQueue::getNextAvailableJob` reads it.
    fn available(&self, now: i64) -> db::Condition {
        let lapsed = now.saturating_sub(seconds(self.settings.retry_after));

        (col("reserved_at").is_null() & col("available_at").le(now)) | col("reserved_at").le(lapsed)
    }

    async fn reserve_from(&self, queue: &str) -> laravel::Result<Option<ReservedRow>> {
        db::transaction(async |_| {
            let now = unix_now();
            let row: Option<(i64, String, i64)> = self
                .jobs_on(queue)
                .select(["id", "payload", "attempts"])
                .filter(self.available(now))
                .order_by("id")
                .lock_for_update()
                .skip_locked()
                .first()
                .await?;
            let Some((id, payload, attempts)) = row else {
                return Ok(None);
            };

            let attempts = attempts + 1;
            self.jobs()
                .filter(col("id").eq(id))
                .update(values! { attempts: attempts, reserved_at: now })
                .await?;

            Ok(Some(ReservedRow {
                jobs: self.jobs(),
                failed_jobs: self.failed_jobs(),
                connection: self.name.clone(),
                id,
                queue: queue.to_owned(),
                stored_queue: self.stored_name(queue),
                payload,
                attempts,
            }))
        })
        .await
    }
}

impl Driver for PhpDatabaseQueue {
    type Job = ReservedRow;

    async fn push(&self, queue: &str, payload: String, delay: Duration) -> laravel::Result<()> {
        self.jobs()
            .insert(row(&self.stored_name(queue), without_scope(payload), delay))
            .await?;

        Ok(())
    }

    async fn reserve(&self, queues: &[String]) -> laravel::Result<Option<ReservedRow>> {
        for queue in queues {
            if let Some(job) = self.reserve_from(queue).await? {
                return Ok(Some(job));
            }
        }

        Ok(None)
    }

    async fn clear(&self, queue: &str) -> laravel::Result<u64> {
        self.jobs_on(queue).delete().await
    }

    async fn sizes(&self, queue: &str) -> laravel::Result<Option<QueueSizes>> {
        let now = unix_now();
        let jobs = self.jobs_on(queue).use_write_connection();
        let pending = jobs.clone().filter(self.available(now));
        let delayed = jobs
            .clone()
            .filter(col("reserved_at").is_null() & col("available_at").gt(now));
        let lapsed = now.saturating_sub(seconds(self.settings.retry_after));
        let reserved = jobs.filter(col("reserved_at").gt(lapsed));

        Ok(Some(QueueSizes {
            pending: pending.count().await?,
            delayed: delayed.count().await?,
            reserved: reserved.count().await?,
            ..QueueSizes::default()
        }))
    }
}

fn row(queue: &str, payload: String, delay: Duration) -> Values {
    let now = unix_now();

    values! {
        queue: queue,
        payload: payload,
        attempts: 0,
        reserved_at: None::<Expr>,
        available_at: now.saturating_add(seconds(delay)),
        created_at: now,
    }
}

/// A job a worker reserved: its row, while it's on its `attempts`th attempt. Another worker that
/// takes the job over moves it to the next attempt, so a stale reservation matches nothing.
pub struct ReservedRow {
    jobs: Builder,
    failed_jobs: Builder,
    connection: String,
    id: i64,
    queue: String,
    /// The queue's name in the tables, which `failed_jobs.queue` records.
    stored_queue: String,
    payload: String,
    attempts: i64,
}

impl ReservedRow {
    fn reservation(&self) -> Builder {
        self.jobs
            .clone()
            .filter(col("id").eq(self.id) & col("attempts").eq(self.attempts))
    }

    /// The row `DatabaseUuidFailedJobProvider::log` writes, keyed by the payload's own id.
    fn failed_row(&self, error: &laravel::Error) -> Values {
        let payload: Option<Value> = serde_json::from_str(&self.payload).ok();
        let field = |name: &str| payload.as_ref()?.get(name)?.as_str().map(str::to_owned);
        let uuid = field("uuid")
            .or_else(|| field("id"))
            .unwrap_or_else(|| laravel::str::uuid().to_string());
        let exception = match php_job(payload.as_ref()) {
            Some(name) => format!(
                "{PHP_JOB_FAILURE} ({name}): the Rust worker can't run PHP-serialized jobs. Drain PHP's queue \
                 before the cutover, or dispatch the job again from Rust.\n{error}"
            ),
            None => error.to_string(),
        };

        values! {
            uuid: uuid,
            connection: self.connection.as_str(),
            queue: self.stored_queue.as_str(),
            payload: self.payload.as_str(),
            exception: exception,
            failed_at: laravel::now().timestamp(),
        }
    }
}

impl ReservedJob for ReservedRow {
    fn queue(&self) -> &str {
        &self.queue
    }

    fn payload(&self) -> &str {
        &self.payload
    }

    fn attempts(&self) -> u32 {
        u32::try_from(self.attempts).unwrap_or(u32::MAX)
    }

    async fn renew(&self) -> laravel::Result<Reservation> {
        let renewed = self
            .reservation()
            .filter(!col("reserved_at").is_null())
            .update(values! { reserved_at: unix_now() })
            .await?;

        Ok(held_if(renewed > 0))
    }

    async fn delete(&self) -> laravel::Result<Reservation> {
        Ok(held_if(self.reservation().delete().await? > 0))
    }

    async fn release(&self, delay: Duration) -> laravel::Result<Reservation> {
        let released = self
            .reservation()
            .update(values! {
                reserved_at: None::<Expr>,
                available_at: unix_now().saturating_add(seconds(delay)),
            })
            .await?;

        Ok(held_if(released > 0))
    }

    /// Records the failure in PHP's `failed_jobs` columns, which the framework's failed-jobs store
    /// (`job_id`, `error`) can't write.
    async fn fail(&self, error: &laravel::Error) -> laravel::Result<Failed> {
        // One transaction, so a job is never deleted without its failure being recorded.
        db::transaction(async |_| {
            if self.delete().await? == Reservation::Lost {
                return Ok(Failed::Lost);
            }

            self.failed_jobs.insert(self.failed_row(error)).await?;

            Ok(Failed::Kept)
        })
        .await
    }
}

/// The class a PHP payload runs (`displayName`), when PHP queued it.
fn php_job(payload: Option<&Value>) -> Option<&str> {
    let payload = payload?;
    payload
        .get("job")?
        .as_str()?
        .starts_with("Illuminate\\")
        .then_some(())?;

    payload.get("displayName")?.as_str()
}

const fn held_if(held: bool) -> Reservation {
    if held { Reservation::Held } else { Reservation::Lost }
}

fn unix_now() -> i64 {
    laravel::now().timestamp().as_second()
}

fn seconds(duration: Duration) -> i64 {
    i64::try_from(duration.as_secs()).unwrap_or(i64::MAX)
}
