//! What the plan has done for a trialing user so far: the movements their banks synced since the trial
//! started, and the share of those that already carry a category:
//! `App\Services\Subscriptions\TrialProgress`. Only bank-synced rows count, because syncing is what the
//! plan sells.

use std::time::Duration;

use laravel::db::{self, FromRow};
use serde_json::{Value, json};

use crate::enums::TransactionSource;
use crate::models::concerns::SoftDeletes;
use crate::models::{Subscription, Transaction, User};
use crate::support::cache_store::SerializedValues;

/// The sources a bank connection writes; everything else the user entered.
const SYNCED_SOURCES: [TransactionSource; 2] = [TransactionSource::EnableBanking, TransactionSource::Wise];

/// Fewer synced movements than this make no case, so nothing is said.
const MIN_SYNCED: i64 = 2;

/// Kept briefly: the banner asks on every page of the trial's last week, and the figures only need to
/// be about right.
const CACHED_FOR: Duration = Duration::from_secs(30 * 60);

/// The figures for the screens that ask on every request, or `null` when there is too little to say:
/// `cachedFor()`. Cached where and as PHP does, so either backend reads what the other counted.
///
/// # Errors
///
/// Fails when the cache or the transactions can't be read.
pub async fn cached(user: &User, subscription: &Subscription) -> laravel::Result<Value> {
    let cache = SerializedValues::database()?;
    let key = format!("trial-progress:{}:{}", user.id, subscription.id);
    if let Some(mut cached) = cache.array(&key).await? {
        return Ok(cached["progress"].take());
    }

    let progress = count(user, subscription).await?;
    cache
        .put_array(&key, &json!({ "progress": progress }), CACHED_FOR)
        .await?;

    Ok(progress)
}

/// The same figures as of now, for an email that is written once: `for()`.
///
/// # Errors
///
/// Fails when the transactions can't be read.
pub async fn count(user: &User, subscription: &Subscription) -> laravel::Result<Value> {
    #[derive(FromRow)]
    struct Counts {
        synced: i64,
        categorized: i64,
    }

    let Counts { synced, categorized } = db::table("transactions")
        .filter(
            Transaction::user_id.eq(user.id)
                & Transaction::not_deleted()
                & Transaction::source.is_in(SYNCED_SOURCES)
                & Transaction::created_at.ge(subscription.created_at),
        )
        .select((
            db::raw!("count(*)").alias("synced"),
            db::raw!("count(category_id)").alias("categorized"),
        ))
        .first()
        .await?
        .ok_or_else(|| laravel::Error::msg("A count answered no row."))?;
    if synced < MIN_SYNCED {
        return Ok(Value::Null);
    }

    Ok(json!({ "synced": synced, "categorizedPercent": categorized * 100 / synced }))
}
