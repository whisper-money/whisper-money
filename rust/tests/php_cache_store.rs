//! The `database` cache store over PHP's `cache` table: `add` as `DatabaseStore::add` runs it.

use laravel::db;
use laravel::prelude::*;
use laravel::stream::{self, StreamExt};
use laravel::task;
use laravel::testing::prelude::*;
use laravel::time::{Timestamp, ToSpan};

/// Where the requests that arrive together keep their cache: a database of its own, as their writes
/// have to be committed.
const COMMITTED: &str = "whisper_money_cache_test";

/// The test application with the cache production uses: PHP's table.
fn shared_cache() -> Application {
    app::testing::configure().with_env("CACHE_STORE", "database").create()
}

/// A live value stays; an expired one is replaced; a missing one is written.
#[laravel::test(app = shared_cache)]
async fn add_writes_a_missing_or_expired_key_and_keeps_a_live_one(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-12-12T10:00:00Z".parse::<Timestamp>()?);
    laravel::cache::put("live", 1_u64, 10.minutes()).await?;
    laravel::cache::put("expired", 1_u64, 1.minutes()).await?;
    app.travel_to("2026-12-12T10:02:00Z".parse::<Timestamp>()?);

    assert!(!laravel::cache::add("live", 2_u64, 1.minutes()).await?);
    assert_eq!(laravel::cache::get::<u64>("live").await?, Some(1));
    assert!(laravel::cache::add("expired", 2_u64, 1.minutes()).await?);
    assert_eq!(laravel::cache::get::<u64>("expired").await?, Some(2));
    assert!(laravel::cache::add("missing", 3_u64, 1.minutes()).await?);
    assert_eq!(laravel::cache::get::<u64>("missing").await?, Some(3));

    Ok(())
}

async fn claim() -> laravel::Result<String> {
    Ok(laravel::cache::add("claimed", 1_u64, 1.minutes()).await?.to_string())
}

/// Counts a hit, as a rate limited page does.
async fn hit() -> laravel::Result<String> {
    laravel::cache::add("claimed", 0_u64, 1.minutes()).await?;

    Ok(laravel::cache::increment("claimed", 1).await?.unwrap_or(0).to_string())
}

/// Takes a lock and keeps it, as dispatching a unique job does.
async fn lock() -> laravel::Result<String> {
    Ok(laravel::cache::lock("claimed", 1.minutes())?
        .acquire()
        .await?
        .to_string())
}

/// The application with production's cache and the pages above, without `refresh_database()`:
/// its one connection would answer the requests one by one.
fn claiming_page() -> Application {
    app::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([
            ("APP_BASE_PATH", concat!(env!("CARGO_MANIFEST_DIR"), "/..")),
            ("APP_ENV", "testing"),
            ("CACHE_STORE", "database"),
            ("DB_CACHE_TABLE", &format!("{COMMITTED}.cache")),
            ("DB_CACHE_LOCK_TABLE", &format!("{COMMITTED}.cache_locks")),
            ("FEATURE_STORE", "memory"),
            ("OTEL_SDK_DISABLED", "true"),
            ("QUEUE_CONNECTION", "sync"),
            ("SESSION_DRIVER", "memory"),
        ])
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.get("/_claim", claim);
                route.get("/_hit", hit);
                route.get("/_lock", lock);
            });
        })
        .create()
}

async fn run(sql: String) -> laravel::Result<()> {
    db::default_connection()?
        .query(db::AssertSqlSafe(sql))
        .unprepared()
        .await?;

    Ok(())
}

/// The answers of eight requests for `path` that arrive while another process holds the row they would
/// all insert into `table`, and then gives it up.
async fn answers_over_a_row_given_up(app: &Application, path: &str, table: &str) -> laravel::Result<Vec<String>> {
    let rows = db::table(format!("{COMMITTED}.{table}"));
    let held = if table == "cache" { "value" } else { "owner" };
    run(format!("DROP DATABASE IF EXISTS {COMMITTED}")).await?;
    run(format!("CREATE DATABASE {COMMITTED}")).await?;
    run(format!(
        "CREATE TABLE {COMMITTED}.{table} (`key` VARCHAR(255) PRIMARY KEY, {held} MEDIUMTEXT NOT NULL, expiration INT NOT NULL)"
    ))
    .await?;
    app.get(path).await.assert_ok();
    let key: String = rows.clone().value("key").await?.expect("the claimed key");
    rows.delete().await?;

    let insert = format!("INSERT INTO {COMMITTED}.{table} VALUES ('{key}', '1', {})", i32::MAX);
    let given_up = task::spawn(db::transaction(async move |_| {
        run(insert).await?;
        task::sleep(500.milliseconds()).await;

        Err::<(), _>(laravel::Error::msg("given up"))
    }));
    task::sleep(100.milliseconds()).await;
    let mut answers: Vec<String> = stream::iter(0..8)
        .map(|_| async {
            let response = app.get(path).await;
            if response.status() == 200 {
                response.text()
            } else {
                response.status().to_string()
            }
        })
        .buffer_unordered(8)
        .collect()
        .await;
    assert!(given_up.await?.is_err());
    run(format!("DROP DATABASE {COMMITTED}")).await?;

    answers.sort();
    Ok(answers)
}

const ONE_OF_THEM: [&str; 8] = ["false", "false", "false", "false", "false", "false", "false", "true"];

/// MySQL cancels all but one of the inserts that wait for a row another process gives up (here one it
/// rolls back), for a deadlock. The first requests after a rate limit expired met it that way, over
/// the rows they deleted, and some answered `500`; so did those of an import, over the lock of the
/// job each transaction dispatches, and their labels and balance were never saved.
#[laravel::test(app = claiming_page)]
async fn requests_that_write_a_row_together_agree_on_one(app: Application) -> laravel::Result<()> {
    assert_eq!(
        answers_over_a_row_given_up(&app, "/_claim", "cache").await?,
        ONE_OF_THEM
    );
    assert_eq!(
        answers_over_a_row_given_up(&app, "/_hit", "cache").await?,
        ["1", "2", "3", "4", "5", "6", "7", "8"]
    );
    assert_eq!(
        answers_over_a_row_given_up(&app, "/_lock", "cache_locks").await?,
        ONE_OF_THEM
    );

    Ok(())
}
