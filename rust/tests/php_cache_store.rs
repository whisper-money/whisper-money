//! The `database` cache store over PHP's `cache` table: `add` as `DatabaseStore::add` runs it.

use laravel::db::{self, values};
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

/// The application with production's cache and a page that claims a key, as a rate limited one does,
/// without `refresh_database()`:
/// its one connection would answer the requests one by one.
fn claiming_page() -> Application {
    app::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([
            ("APP_BASE_PATH", concat!(env!("CARGO_MANIFEST_DIR"), "/..")),
            ("APP_ENV", "testing"),
            ("CACHE_STORE", "database"),
            ("DB_CACHE_TABLE", &format!("{COMMITTED}.cache")),
            ("FEATURE_STORE", "memory"),
            ("OTEL_SDK_DISABLED", "true"),
            ("QUEUE_CONNECTION", "sync"),
            ("SESSION_DRIVER", "memory"),
        ])
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.get("/_claim", claim);
            });
        })
        .create()
}

fn cache() -> db::Builder {
    db::table(format!("{COMMITTED}.cache"))
}

async fn run(sql: String) -> laravel::Result<()> {
    db::default_connection()?
        .query(db::AssertSqlSafe(sql))
        .unprepared()
        .await?;

    Ok(())
}

/// MySQL cancels all but one of the inserts that wait for a row another process gives up (here one it
/// rolls back), for a deadlock. The first requests after a rate limit expired met it that way, over
/// the rows they deleted, and some answered `500`.
#[laravel::test(app = claiming_page)]
async fn requests_that_add_a_key_together_agree_on_one(app: Application) -> laravel::Result<()> {
    run(format!("DROP DATABASE IF EXISTS {COMMITTED}")).await?;
    run(format!("CREATE DATABASE {COMMITTED}")).await?;
    run(format!(
        "CREATE TABLE {COMMITTED}.cache (`key` VARCHAR(255) PRIMARY KEY, value MEDIUMTEXT NOT NULL, expiration INT NOT NULL)"
    ))
    .await?;
    app.get("/_claim").await.assert_ok();
    let key: String = cache().value("key").await?.expect("the claimed key");
    cache().delete().await?;

    let given_up = task::spawn(db::transaction(async move |_| {
        cache()
            .insert(values! { key: key, value: "1", expiration: i32::MAX })
            .await?;
        task::sleep(500.milliseconds()).await;

        Err::<(), _>(laravel::Error::msg("given up"))
    }));
    task::sleep(100.milliseconds()).await;
    let mut answers: Vec<String> = stream::iter(0..8)
        .map(|_| async {
            let response = app.get("/_claim").await;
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
    assert_eq!(
        answers,
        ["false", "false", "false", "false", "false", "false", "false", "true"]
    );

    Ok(())
}
