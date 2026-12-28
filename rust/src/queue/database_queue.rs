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
//! [`LEGACY_JOB_FAILURE`] in `failed_jobs.exception`, rather than dropping it: drain PHP's queue before the
//! cutover ("Queue cutover" in `rust/README.md`).

use std::time::Duration;

use laravel::config;
use laravel::config::DriverSettings;
use laravel::config::queue::{ConnectionConfig, Queue};
use laravel::db::{self, Builder, Expr, Values, col, values};
use laravel::queue::{Driver, Failed, QueueSizes, Reservation, ReservedJob};
use laravel::time::Timestamp;
use serde_json::Value;

use crate::services::error_tracking::without_scope;

/// The start of `failed_jobs.exception` for a job PHP queued, which the Rust worker can't run.
pub const LEGACY_JOB_FAILURE: &str = "Queued by the PHP app";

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
pub struct DatabaseQueue {
    /// The connection's name, which `failed_jobs.connection` records.
    pub name: String,
    pub settings: Settings,
}

impl DatabaseQueue {
    /// The connection `config/queue.php` names `name`.
    ///
    /// # Errors
    ///
    /// Fails when no connection of this driver has that name.
    ///
    /// # Panics
    ///
    /// Panics outside an application context.
    pub fn configured(name: &str) -> laravel::Result<Self> {
        let config = config();
        let queue = config.section::<Queue>();
        let Some(ConnectionConfig::Custom(connection)) = queue.connections.get(name) else {
            return Err(laravel::Error::msg(format!(
                "the `{name}` queue connection doesn't keep its jobs in PHP's tables"
            )));
        };
        let settings = DriverSettings::downcast::<Settings>(connection.settings.as_ref(), "the queue connection")?;

        Ok(Self {
            name: name.to_owned(),
            settings: settings.clone(),
        })
    }

    /// `DatabaseUuidFailedJobProvider::all`, the latest first, of one queue or of all.
    ///
    /// # Errors
    ///
    /// Fails when the table can't be read.
    pub async fn failed(&self, queue: Option<&str>) -> laravel::Result<Vec<FailedJob>> {
        let rows: Vec<FailedColumns> = self
            .failed_jobs()
            .select(FAILED_COLUMNS)
            .when_some(queue, |jobs, queue| jobs.filter(col("queue").eq(queue)))
            .order_by(col("id").desc())
            .get()
            .await?;

        Ok(rows.into_iter().map(FailedJob::from).collect())
    }

    /// `DatabaseUuidFailedJobProvider::ids`, the latest first.
    ///
    /// # Errors
    ///
    /// Fails when the table can't be read.
    pub async fn failed_ids(&self, queue: Option<&str>) -> laravel::Result<Vec<String>> {
        self.failed_jobs()
            .when_some(queue, |jobs, queue| jobs.filter(col("queue").eq(queue)))
            .order_by(col("id").desc())
            .pluck("uuid")
            .await
    }

    /// `DatabaseUuidFailedJobProvider::find`.
    ///
    /// # Errors
    ///
    /// Fails when the table can't be read.
    pub async fn find_failed(&self, uuid: &str) -> laravel::Result<Option<FailedJob>> {
        let row: Option<FailedColumns> = self
            .failed_jobs()
            .select(FAILED_COLUMNS)
            .filter(col("uuid").eq(uuid))
            .first()
            .await?;

        Ok(row.map(FailedJob::from))
    }

    /// `DatabaseUuidFailedJobProvider::forget`: whether there was one.
    ///
    /// # Errors
    ///
    /// Fails when the table can't be written.
    pub async fn forget_failed(&self, uuid: &str) -> laravel::Result<bool> {
        Ok(self.failed_jobs().filter(col("uuid").eq(uuid)).delete().await? > 0)
    }

    /// `DatabaseUuidFailedJobProvider::flush`: those that failed up to `until`, of one queue or of all.
    ///
    /// # Errors
    ///
    /// Fails when the table can't be written.
    pub async fn flush_failed(&self, until: Option<Timestamp>, queue: Option<&str>) -> laravel::Result<()> {
        self.failed_jobs()
            .when_some(until, |jobs, until| jobs.filter(col("failed_at").le(until)))
            .when_some(queue, |jobs, queue| jobs.filter(col("queue").eq(queue)))
            .delete()
            .await?;

        Ok(())
    }

    /// Queues a job this backend failed again, as `queue:retry` does: due now, its attempts and the
    /// window of its `retry_until` starting over. The two writes are one transaction, so a job is
    /// never queued twice or lost.
    ///
    /// # Errors
    ///
    /// Fails when the payload isn't one Rust queued or the tables can't be written.
    pub async fn retry(&self, job: &FailedJob) -> laravel::Result<()> {
        let mut payload: Value = serde_json::from_str(&job.payload)?;
        payload["dispatched_at"] = unix_now().into();

        db::transaction(async |_| {
            if self.forget_failed(&job.uuid).await? {
                self.jobs()
                    .insert(row(&job.queue, payload.to_string(), Duration::ZERO))
                    .await?;
            }

            Ok(())
        })
        .await
    }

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

impl Driver for DatabaseQueue {
    type Job = ReservedRow;

    async fn push(&self, queue: &str, payload: String, delay: Duration) -> laravel::Result<()> {
        // In a transaction because the framework runs a lone write again when the connection drops,
        // which would queue the job twice if the first had been committed.
        db::transaction(async |_| {
            self.jobs()
                .insert(row(&self.stored_name(queue), without_scope(payload), delay))
                .await?;

            Ok(())
        })
        .await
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
                "{LEGACY_JOB_FAILURE} ({name}): the Rust worker can't run PHP-serialized jobs. Drain PHP's queue \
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

const FAILED_COLUMNS: [&str; 5] = ["uuid", "connection", "queue", "payload", "failed_at"];

type FailedColumns = (String, String, String, String, Timestamp);

/// A row of `failed_jobs`, whichever backend wrote it.
pub struct FailedJob {
    pub uuid: String,
    pub connection: String,
    pub queue: String,
    pub payload: String,
    pub failed_at: Timestamp,
}

impl From<FailedColumns> for FailedJob {
    fn from((uuid, connection, queue, payload, failed_at): FailedColumns) -> Self {
        Self {
            uuid,
            connection,
            queue,
            payload,
            failed_at,
        }
    }
}

impl FailedJob {
    /// `ListFailedCommand::extractJobName`: the job PHP's `displayName` names, or the payload's own
    /// `job`. A job queued by Rust has a `display_name` when its `job` doesn't tell what it is, as in
    /// the framework's mails: there it's the mailable.
    #[must_use]
    pub fn class(&self) -> String {
        let Ok(payload) = serde_json::from_str::<Value>(&self.payload) else {
            return String::new();
        };
        let name = |field: &str| payload.get(field)?.as_str().filter(|name| !name.is_empty());
        let command = payload.pointer("/data/command").and_then(Value::as_str);
        let class = match command {
            Some(command) => name("displayName")
                .or_else(|| command.split('"').nth(1).filter(|class| !class.is_empty()))
                .or_else(|| name("job")),
            None => name("display_name").or_else(|| name("job")),
        };

        class.unwrap_or_default().to_owned()
    }

    /// Whether Rust queued it, and so its workers can run it.
    #[must_use]
    pub fn is_rusts(&self) -> bool {
        serde_json::from_str::<Value>(&self.payload)
            .is_ok_and(|payload| payload.get("dispatched_at").is_some() && php_job(Some(&payload)).is_none())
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
