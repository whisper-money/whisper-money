//! The banks the landing page shows, as `routes/web.php` works them out for `/`.

use std::time::Duration;

use laravel::db::{self, FromRow, col};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::models::Bank;
use crate::models::concerns::SoftDeletes;
use crate::support::cache_store::SerializedValues;

const CACHE_KEY: &str = "popular-banks";
const CACHED_FOR: Duration = Duration::from_secs(24 * 60 * 60);
const LIMIT: u64 = 300;

#[derive(Clone, Debug, Deserialize, FromRow, PartialEq, Eq, Serialize)]
pub struct PopularBank {
    pub name: String,
    pub logo: String,
}

/// The public banks with a logo, the ones with most accounts first, then those with an account
/// connected in Spain, then by name. Kept for a day where and as PHP keeps them, since both
/// backends read the entry.
///
/// # Errors
///
/// Fails when the cache or the banks can't be read.
pub async fn popular_banks() -> laravel::Result<Vec<PopularBank>> {
    let cache = SerializedValues::database()?;
    if let Some(banks) = cache
        .list(CACHE_KEY)
        .await?
        .and_then(|banks| serde_json::from_value(banks.into()).ok())
    {
        return Ok(banks);
    }

    let banks = ranked().await?;
    cache.put_array(CACHE_KEY, &json!(banks), CACHED_FOR).await?;

    Ok(banks)
}

async fn ranked() -> laravel::Result<Vec<PopularBank>> {
    db::table("banks")
        .filter(Bank::user_id.is_null() & Bank::logo.is_not_null() & Bank::logo.ne("") & Bank::not_deleted())
        .select((
            "name",
            "logo",
            db::raw!(
                "(select count(*) from accounts where accounts.bank_id = banks.id and accounts.deleted_at is null)"
            )
            .alias("accounts_count"),
            db::raw!(
                "exists(select * from accounts \
                 join banking_connections on banking_connections.id = accounts.banking_connection_id \
                 where accounts.bank_id = banks.id and accounts.deleted_at is null \
                 and banking_connections.aspsp_country = 'ES' and banking_connections.deleted_at is null)"
            )
            .alias("has_spanish_accounts"),
        ))
        .order_by(col("accounts_count").desc())
        .order_by(col("has_spanish_accounts").desc())
        .order_by(col("name"))
        .limit(LIMIT)
        .get()
        .await
}
