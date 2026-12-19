//! The `database` cache store over PHP's `cache` table: `add` as `DatabaseStore::add` runs it.

use laravel::testing::prelude::*;
use laravel::time::{Timestamp, ToSpan};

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
