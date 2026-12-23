//! The queue as production runs it: the `database` connection over PHP's `jobs` and `failed_jobs`
//! tables, the worker's retries and backoff, the PHP payloads left at the cutover, and the job
//! middleware of `app::queue::middleware`. Also ports `tests/Feature/QueueConfigTest.php`.

use std::time::Duration;

use app::jobs::{GenerateHistoricalLoanBalancesJob, GenerateHistoricalRealEstateBalancesJob};
use app::parity::PortOf;
use app::queue::middleware::{
    RateLimited, ReleaseUniqueLock, WithoutOverlapping, dispatch_unique, rate_limited_emails, unique_lock_key,
};
use app::queue::php_database::PHP_JOB_FAILURE;
use app::queue::{self as queues};
use laravel::cache;
use laravel::db::{self, col, values};
use laravel::queue::{IntoMiddleware, Job, Queueable, job};
use laravel::testing::prelude::*;
use serde::Serialize;

/// The test application with the queue and cache production uses: PHP's tables.
fn production_queue() -> Application {
    app::testing::configure()
        .with_envs([("QUEUE_CONNECTION", "database"), ("CACHE_STORE", "database")])
        .create()
}

#[derive(Queueable, Serialize)]
pub struct Succeeds {
    pub id: i64,
}

#[job(tries = 3)]
impl Succeeds {
    async fn handle(self) -> laravel::Result<()> {
        Ok(())
    }
}

impl PortOf for Succeeds {
    const PHP_CLASS: &'static str = "App\\Jobs\\Succeeds";
}

#[derive(Queueable, Serialize)]
pub struct AlwaysFails;

#[job(tries = 3, backoff = [10.seconds(), 30.seconds()])]
impl AlwaysFails {
    async fn handle(self) -> laravel::Result<()> {
        Err(laravel::Error::msg("the bank didn't answer"))
    }
}

#[derive(Queueable, Serialize)]
pub struct UniqueSync {
    pub connection_id: i64,
}

#[job]
impl UniqueSync {
    fn middleware(&self) -> impl IntoMiddleware {
        ReleaseUniqueLock::new::<Self>(self.connection_id)
    }

    async fn handle(self) -> laravel::Result<()> {
        Ok(())
    }
}

impl PortOf for UniqueSync {
    const PHP_CLASS: &'static str = "App\\Jobs\\SyncBankingConnectionJob";
}

#[derive(Queueable, Serialize)]
pub struct RebuildForUser {
    pub user_id: String,
}

#[job]
impl RebuildForUser {
    fn middleware(&self) -> impl IntoMiddleware {
        WithoutOverlapping::new::<Self>(&self.user_id)
            .release_after(Duration::from_secs(10))
            .expire_after(Duration::from_secs(600))
    }

    async fn handle(self) -> laravel::Result<()> {
        Ok(())
    }
}

impl PortOf for RebuildForUser {
    const PHP_CLASS: &'static str = "App\\Jobs\\RebuildCatchAllBudgetPeriods";
}

#[derive(Queueable, Serialize)]
pub struct SendsMail;

#[job]
impl SendsMail {
    fn middleware(&self) -> impl IntoMiddleware {
        rate_limited_emails()
    }

    async fn handle(self) -> laravel::Result<()> {
        Ok(())
    }
}

type JobRow = (i64, String, String, i64, Option<i64>, i64, i64);

async fn job_rows() -> laravel::Result<Vec<JobRow>> {
    db::table("jobs")
        .select([
            "id",
            "queue",
            "payload",
            "attempts",
            "reserved_at",
            "available_at",
            "created_at",
        ])
        .order_by("id")
        .get()
        .await
}

async fn failed_rows() -> laravel::Result<Vec<(String, String, String, String, String)>> {
    db::table("failed_jobs")
        .select(["uuid", "connection", "queue", "payload", "exception"])
        .get()
        .await
}

fn unix_now() -> i64 {
    laravel::now().timestamp().as_second()
}

async fn work(app: &Application) {
    app.command("queue:work database --stop-when-empty")
        .await
        .assert_successful();
}

#[laravel::test(app = production_queue)]
async fn a_dispatched_job_lands_in_the_php_jobs_table(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let now = unix_now();

    Succeeds { id: 1 }.dispatch().await?;
    Succeeds { id: 2 }
        .dispatch()
        .on_queue(queues::EMAILS)
        .delay(30.seconds())
        .await?;

    let rows = job_rows().await?;
    assert_eq!(rows.len(), 2);
    let (_, queue, payload, attempts, reserved_at, available_at, created_at) = &rows[0];
    assert_eq!((queue.as_str(), *attempts, *reserved_at), ("default", 0, None));
    assert_eq!((*available_at, *created_at), (now, now));
    assert!(payload.contains("\"id\":1"), "{payload}");
    assert_eq!((rows[1].1.as_str(), rows[1].5), ("emails", now + 30));

    Ok(())
}

#[laravel::test(app = production_queue)]
async fn the_worker_runs_a_job_and_deletes_its_row(app: Application) -> laravel::Result<()> {
    Succeeds { id: 1 }.dispatch().await?;

    work(&app).await;

    assert!(job_rows().await?.is_empty());
    assert!(failed_rows().await?.is_empty());

    Ok(())
}

#[laravel::test(app = production_queue)]
async fn a_failing_job_is_retried_after_its_backoff_then_recorded_in_failed_jobs(
    app: Application,
) -> laravel::Result<()> {
    app.freeze_second();
    let id = AlwaysFails.dispatch().await?;

    work(&app).await;
    let (_, _, _, attempts, reserved_at, available_at, _) = job_rows().await?.remove(0);
    assert_eq!((attempts, reserved_at, available_at), (1, None, unix_now() + 10));

    // Not due yet: the worker leaves it alone.
    work(&app).await;
    assert_eq!(job_rows().await?[0].3, 1);

    app.travel(10.seconds());
    work(&app).await;
    let (_, _, _, attempts, _, available_at, _) = job_rows().await?.remove(0);
    assert_eq!((attempts, available_at), (2, unix_now() + 30));

    app.travel(30.seconds());
    work(&app).await;
    assert!(job_rows().await?.is_empty());
    let failed = failed_rows().await?;
    assert_eq!(failed.len(), 1);
    let (uuid, connection, queue, payload, exception) = &failed[0];
    assert_eq!(
        (uuid.as_str(), connection.as_str(), queue.as_str()),
        (id.to_string().as_str(), "database", "default")
    );
    assert!(payload.contains("AlwaysFails"), "{payload}");
    assert!(exception.contains("the bank didn't answer"), "{exception}");

    Ok(())
}

#[laravel::test(app = production_queue)]
async fn a_job_php_queued_fails_with_the_cutover_message_instead_of_vanishing(app: Application) -> laravel::Result<()> {
    let payload = r#"{"uuid":"0b6f1c9e-5f3e-4d7a-9f1e-2c3d4e5f6a7b","displayName":"App\\Jobs\\SyncBankingConnectionJob","job":"Illuminate\\Queue\\CallQueuedHandler@call","maxTries":null,"data":{"commandName":"App\\Jobs\\SyncBankingConnectionJob","command":"O:32:\"App\\Jobs\\SyncBankingConnectionJob\":0:{}"}}"#;
    let now = unix_now();
    db::table("jobs")
        .insert(values! { queue: "default", payload: payload, attempts: 0, available_at: now, created_at: now })
        .await?;

    work(&app).await;

    assert!(job_rows().await?.is_empty());
    let failed = failed_rows().await?;
    assert_eq!(failed.len(), 1);
    let (uuid, connection, _, stored, exception) = &failed[0];
    assert_eq!(
        (uuid.as_str(), connection.as_str()),
        ("0b6f1c9e-5f3e-4d7a-9f1e-2c3d4e5f6a7b", "database")
    );
    assert_eq!(stored, payload);
    assert!(
        exception.starts_with(&format!("{PHP_JOB_FAILURE} (App\\Jobs\\SyncBankingConnectionJob)")),
        "{exception}"
    );

    Ok(())
}

#[laravel::test(app = production_queue)]
async fn a_retried_job_starts_over(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let id = AlwaysFails.dispatch().await?.to_string();
    for wait in [10, 30, 0] {
        work(&app).await;
        app.travel(wait.seconds());
    }
    assert_eq!(failed_rows().await?.len(), 1);
    app.travel(1.hours());

    app.command(&format!("queue:retry {id}")).await.assert_successful();

    assert!(failed_rows().await?.is_empty());
    let (_, queue, payload, attempts, reserved_at, available_at, _) = job_rows().await?.remove(0);
    assert_eq!(
        (queue.as_str(), attempts, reserved_at, available_at),
        ("default", 0, None, unix_now())
    );
    assert!(
        payload.contains(&format!("\"dispatched_at\":{}", unix_now())),
        "{payload}"
    );

    for wait in [10, 30, 0] {
        assert!(failed_rows().await?.is_empty());
        work(&app).await;
        app.travel(wait.seconds());
    }
    assert_eq!(failed_rows().await?[0].0, id);

    Ok(())
}

#[laravel::test(app = production_queue)]
async fn retrying_every_job_leaves_the_ones_php_queued_to_php(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let payload = r#"{"uuid":"0b6f1c9e-5f3e-4d7a-9f1e-2c3d4e5f6a7b","displayName":"App\\Jobs\\SyncBankingConnectionJob","job":"Illuminate\\Queue\\CallQueuedHandler@call","data":{"command":"O:32:\"App\\Jobs\\SyncBankingConnectionJob\":0:{}"}}"#;
    let now = unix_now();
    db::table("jobs")
        .insert(values! { queue: "default", payload: payload, attempts: 0, available_at: now, created_at: now })
        .await?;
    AlwaysFails.dispatch().await?;
    for wait in [10, 30, 0] {
        work(&app).await;
        app.travel(wait.seconds());
    }
    assert_eq!(failed_rows().await?.len(), 2);

    let ran = app.command("queue:retry all").await;
    ran.assert_exit_code(1);

    assert!(
        ran.output()
            .contains("Failed job [0b6f1c9e-5f3e-4d7a-9f1e-2c3d4e5f6a7b] was queued by the PHP app"),
        "{}",
        ran.output()
    );
    assert_eq!(job_rows().await?.len(), 1);
    let left = failed_rows().await?;
    assert_eq!((left.len(), left[0].3.as_str()), (1, payload));

    Ok(())
}

#[laravel::test(app = production_queue)]
async fn a_reservation_older_than_retry_after_goes_to_another_worker(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    Succeeds { id: 1 }.dispatch().await?;
    let now = unix_now();
    db::table("jobs")
        .update(values! { attempts: 1, reserved_at: now - 899 })
        .await?;

    work(&app).await;
    assert_eq!(
        job_rows().await?.len(),
        1,
        "a reservation younger than retry_after holds"
    );

    db::table("jobs").update(values! { reserved_at: now - 900 }).await?;
    work(&app).await;
    assert!(job_rows().await?.is_empty());

    Ok(())
}

#[laravel::test(app = production_queue)]
async fn a_unique_job_is_queued_once_until_it_has_run(app: Application) -> laravel::Result<()> {
    let first = dispatch_unique(UniqueSync { connection_id: 7 }, 7, Duration::from_secs(1800)).await?;
    let second = dispatch_unique(UniqueSync { connection_id: 7 }, 7, Duration::from_secs(1800)).await?;
    let other = dispatch_unique(UniqueSync { connection_id: 8 }, 8, Duration::from_secs(1800)).await?;

    assert!(first.is_some() && second.is_none() && other.is_some());
    assert_eq!(job_rows().await?.len(), 2);
    // Locks are written outside the test's transaction, so other workers see them at once.
    let locks: Vec<String> = db::default_connection()?
        .outside_transaction()
        .table("cache_locks")
        .pluck("key")
        .await?;
    let lock = unique_lock_key::<UniqueSync>(7);
    let prefix = locks
        .iter()
        .find_map(|key| key.strip_suffix(&lock))
        .unwrap_or_else(|| panic!("the lock lives in PHP's cache_locks table: {locks:?}"));
    assert!(
        prefix.ends_with("-cache-"),
        "PHP's prefix, `Str::slug(APP_NAME).'-cache-'`: {prefix}"
    );

    work(&app).await;

    assert!(
        dispatch_unique(UniqueSync { connection_id: 7 }, 7, Duration::from_secs(1800))
            .await?
            .is_some()
    );

    Ok(())
}

#[laravel::test(app = production_queue)]
async fn an_overlapping_run_is_released_and_a_free_one_runs(app: Application) -> laravel::Result<()> {
    let held = cache::lock(
        "laravel-queue-overlap:App\\Jobs\\RebuildCatchAllBudgetPeriods:u-1",
        600.seconds(),
    )?;
    assert!(held.acquire().await?);

    app.job(RebuildForUser { user_id: "u-1".into() })
        .await
        .assert_released_after(10.seconds());
    app.job(RebuildForUser { user_id: "u-2".into() })
        .await
        .assert_succeeded();

    held.release().await?;
    app.job(RebuildForUser { user_id: "u-1".into() })
        .await
        .assert_succeeded();
    assert!(held.acquire().await?, "the run frees its lock");
    held.release().await?;

    Ok(())
}

#[laravel::test(app = production_queue)]
async fn the_emails_limiter_releases_the_eleventh_job_of_a_second(app: Application) -> laravel::Result<()> {
    app.freeze_time();
    for _ in 0..10 {
        app.job(SendsMail).await.assert_succeeded();
    }

    app.job(SendsMail).await.assert_released_after(1.seconds());

    app.travel(1.seconds());
    app.job(SendsMail).await.assert_succeeded();

    Ok(())
}

#[laravel::test]
async fn a_limiter_no_one_defined_lets_the_job_through(app: Application) {
    #[derive(Queueable, Serialize)]
    pub struct Unlimited;

    #[job]
    impl Unlimited {
        fn middleware(&self) -> impl IntoMiddleware {
            RateLimited::new("nobody")
        }

        async fn handle(self) -> laravel::Result<()> {
            Ok(())
        }
    }

    app.job(Unlimited).await.assert_succeeded();
}

#[laravel::test(app = production_queue)]
async fn the_cache_keeps_php_unix_second_expirations(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    cache::put("greeting", "hola", 60.seconds()).await?;

    let expiration: Option<i64> = db::table("cache")
        .filter(col("key").like("%greeting"))
        .value("expiration")
        .await?;
    assert_eq!(expiration, Some(unix_now() + 60));
    assert_eq!(cache::get::<String>("greeting").await?.as_deref(), Some("hola"));
    assert_eq!(cache::increment_or_add("hits", 2, 60.seconds()).await?, 2);
    assert_eq!(cache::increment("hits", 3).await?, Some(5));

    app.travel(61.seconds());
    assert_eq!(cache::get::<String>("greeting").await?, None);

    Ok(())
}

/// `tests/Feature/QueueConfigTest.php`: a job that outlives `retry_after` is handed to a second
/// worker. Rust's worker renews its reservation while a job runs, but a job's ceiling still stays
/// below it, as in PHP.
#[laravel::test]
async fn every_queued_job_timeout_stays_below_the_database_queue_retry_after() {
    let retry_after = Duration::from_secs(900);
    let timeouts = [
        GenerateHistoricalLoanBalancesJob::options().timeout,
        GenerateHistoricalRealEstateBalancesJob::options().timeout,
    ];

    for timeout in timeouts {
        // The worker's default ceiling is 60 seconds.
        let timeout = timeout.map_or(Duration::from_secs(60), Duration::from);
        assert!(timeout < retry_after, "{timeout:?} >= retry_after");
    }
}

/// `tests/Feature/QueueConfigTest.php`: a job on a queue no production worker reads never runs.
#[laravel::test]
async fn a_production_worker_reads_the_budget_backfill_queue() {
    let supervisor = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../docker/supervisor/supervisord.conf"
    ))
    .expect("the supervisor config");
    let queues: Vec<&str> = supervisor
        .lines()
        .filter_map(|line| line.split("queue:work ").nth(1))
        .filter_map(|work| {
            work.split_whitespace()
                .find_map(|option| option.strip_prefix("--queue="))
        })
        .flat_map(|queues| queues.split(','))
        .collect();

    for queue in [
        queues::BUDGETS,
        queues::DEFAULT,
        queues::EMAILS,
        queues::CARDS,
        queues::AI,
    ] {
        assert!(queues.contains(&queue), "no worker reads `{queue}`: {queues:?}");
    }
}

/// The Rust image runs the PHP one's workers: the same queues, in as many processes.
#[test]
fn the_rust_image_runs_the_workers_of_the_php_one() {
    let workers = |file: &str| {
        let config = std::fs::read_to_string(format!("{}/../docker/{file}", env!("CARGO_MANIFEST_DIR"))).unwrap();
        let mut workers: Vec<(String, String)> = config
            .split("\n[program:")
            .filter_map(|program| {
                let setting = |name: &str| program.lines().find_map(|line| line.strip_prefix(name));
                let work = setting("command=")?.split_once("queue:work ")?.1;
                let queues = work.split_whitespace().find(|option| option.starts_with("--queue="))?;
                Some((queues.to_owned(), setting("numprocs=").unwrap_or("1").to_owned()))
            })
            .collect();
        workers.sort();
        workers
    };

    let php = workers("supervisor/supervisord.conf");
    assert_eq!(php.len(), 4);
    assert_eq!(workers("rust/supervisord.conf"), php);
}

/// A ported job without `$tries` takes the `--tries` of the worker that reads its queue.
#[laravel::test]
async fn the_tries_of_each_queue_follow_its_production_worker() {
    let supervisor = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../docker/supervisor/supervisord.conf"
    ))
    .expect("the supervisor config");

    for work in supervisor.lines().filter_map(|line| line.split("queue:work ").nth(1)) {
        let option = |name: &str| work.split_whitespace().find_map(|option| option.strip_prefix(name));
        let tries: u32 = option("--tries=").expect("every worker sets --tries").parse().unwrap();
        for queue in option("--queue=").expect("every worker names its queues").split(',') {
            assert_eq!(queues::worker_tries(queue), tries, "`{queue}`");
        }
    }
}

/// PHP's queued listeners run on the `budgets,default` worker, which tries a job three times; one that
/// declares no tries here gets a single attempt.
#[test]
fn every_queued_listener_is_tried_as_often_as_php_tries_it() {
    let source = include_str!("../src/listeners.rs");
    let queued: Vec<&str> = source
        .split("#[listener(")
        .skip(1)
        .filter_map(|rest| rest.split(")]").next())
        .filter(|options| options.contains("queued"))
        .collect();
    let tries = format!("tries = {}", queues::worker_tries(queues::DEFAULT));

    assert!(!queued.is_empty());
    assert!(queued.iter().all(|options| options.contains(&tries)), "{queued:?}");
}

/// A Rust process beside PHP on its database, with queues of its own.
fn prefixed_queue() -> Application {
    app::testing::configure()
        .with_envs([
            ("QUEUE_CONNECTION", "database"),
            ("CACHE_STORE", "database"),
            ("DB_QUEUE_PREFIX", "beta-"),
        ])
        .create()
}

#[laravel::test(app = prefixed_queue)]
async fn a_prefix_keeps_its_jobs_and_phps_apart(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let now = unix_now();
    for queue in ["default", queues::EMAILS] {
        db::table("jobs")
            .insert(values! { queue: queue, payload: "{}", attempts: 0, available_at: now, created_at: now })
            .await?;
    }
    Succeeds { id: 1 }.dispatch().await?;
    Succeeds { id: 2 }.dispatch().on_queue(queues::EMAILS).await?;

    let stored: Vec<String> = db::table("jobs").order_by("id").pluck("queue").await?;
    assert_eq!(stored, ["default", "emails", "beta-default", "beta-emails"]);

    app.command("queue:work database --queue=emails,default --stop-when-empty")
        .await
        .assert_successful();

    let left: Vec<String> = db::table("jobs").order_by("id").pluck("queue").await?;
    assert_eq!(left, ["default", "emails"]);
    assert!(failed_rows().await?.is_empty());

    Ok(())
}

#[laravel::test(app = prefixed_queue)]
async fn a_job_that_fails_under_a_prefix_stays_under_it(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    AlwaysFails.dispatch().await?;
    for wait in [10, 30] {
        work(&app).await;
        assert_eq!(job_rows().await?[0].1, "beta-default");
        app.travel(wait.seconds());
    }
    work(&app).await;

    assert_eq!(failed_rows().await?[0].2, "beta-default");

    Ok(())
}
