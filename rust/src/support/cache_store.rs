//! The `database` cache store over the PHP app's `cache` and `cache_locks` tables.
//!
//! The framework's own `database` store writes `expiration` as a timestamp, where PHP's
//! `DatabaseStore` keeps Unix seconds in an `int` column. This store keeps PHP's shape, so the
//! scheduler's overlap locks, the queue's unique and overlap locks, rate limits and worker restart
//! signals are shared by every process, as they are in PHP with `CACHE_STORE=database`.
//!
//! Values don't carry over between the backends: PHP stores `serialize()`d values, Rust JSON, so
//! each reads the other's as missing or undecodable. Locks do: a lock row is a key, an owner and an
//! expiry in both. A key both backends read and write goes through [`SerializedValues`] instead, which keeps
//! PHP's serialization.

use std::collections::{BTreeMap, HashMap};
use std::time::Duration;

use laravel::cache::Store;
use laravel::config::DriverSettings;
use laravel::config::cache::{Cache, StoreConfig};
use laravel::db::{self, Builder, Values, col, values};
use serde_json::Value;

use crate::support::serialization::{
    serialize_string, serialize_string_map, serialize_value, unserialize_string, unserialize_string_map,
    unserialize_value,
};

/// The latest expiry PHP's signed `int` column holds (2038), where a longer lifetime is cut.
const MAX_EXPIRATION: i64 = i32::MAX as i64;

/// How many times `add`, `increment` and `acquire_lock` try their write when MySQL cancels it for a deadlock.
const ATTEMPTS: u32 = 3;

/// Where the store keeps values and locks, as `config/cache.php` reads it.
#[derive(Debug, Clone)]
pub struct Settings {
    /// `DB_CACHE_CONNECTION`, or `None` for the default connection.
    pub connection: Option<String>,
    /// `DB_CACHE_TABLE`, `cache` by default.
    pub table: String,
    /// `DB_CACHE_LOCK_CONNECTION`, or the values' connection.
    pub lock_connection: Option<String>,
    /// `DB_CACHE_LOCK_TABLE`, `cache_locks` by default.
    pub lock_table: String,
}

pub struct DatabaseCache {
    pub settings: Settings,
}

impl DatabaseCache {
    fn values(&self) -> Builder {
        db::table(self.settings.table.as_str()).when_some(self.settings.connection.clone(), Builder::connection)
    }

    fn connection(&self) -> laravel::Result<db::Connection> {
        match &self.settings.connection {
            Some(name) => db::connection(name),
            None => db::default_connection(),
        }
    }

    /// Locks stay outside any open transaction, so other processes see a lock while it's held.
    fn locks(&self) -> laravel::Result<Builder> {
        let connection = match self
            .settings
            .lock_connection
            .as_ref()
            .or(self.settings.connection.as_ref())
        {
            Some(name) => db::connection(name)?,
            None => db::default_connection()?,
        };

        Ok(connection
            .outside_transaction()
            .table(self.settings.lock_table.as_str()))
    }
}

/// PHP's `database` store read and written in PHP's own format, for the keys both backends share
/// a value under (a Stripe price id checkout reads), where a JSON value would make PHP's
/// `unserialize()` warn.
pub struct SerializedValues {
    store: DatabaseCache,
    prefix: String,
}

impl SerializedValues {
    /// The `database` store of `config/cache.php`, with the cache's prefix.
    ///
    /// # Errors
    ///
    /// Fails when the config has no `database` store of this driver.
    ///
    /// # Panics
    ///
    /// Panics outside an application context.
    pub fn database() -> laravel::Result<Self> {
        let cache = laravel::config().section::<Cache>().clone();
        let Some(StoreConfig::Custom(store)) = cache.stores.get("database") else {
            return Err(laravel::Error::msg("the cache config has no `database` store"));
        };
        let settings = DriverSettings::downcast::<Settings>(store.settings.as_ref(), "the `database` cache store")?;

        Ok(Self {
            store: DatabaseCache {
                settings: settings.clone(),
            },
            prefix: cache.prefix,
        })
    }

    /// `Cache::get($key)` of a string: none when the key is missing, expired, or holds anything
    /// but a string (PHP's `remember()` stores a `null` it computed as `N;`, which reads as a miss).
    ///
    /// # Errors
    ///
    /// Fails when the table can't be read.
    pub async fn string(&self, key: &str) -> laravel::Result<Option<String>> {
        Ok(self
            .store
            .get(&self.key(key))
            .await?
            .as_deref()
            .and_then(unserialize_string))
    }

    /// `Cache::put($key, $value, $ttl)`, storing `null` as PHP does.
    ///
    /// # Errors
    ///
    /// Fails when the table can't be written.
    pub async fn put_string(&self, key: &str, value: Option<&str>, ttl: Duration) -> laravel::Result<()> {
        let serialized = value.map_or_else(|| "N;".to_owned(), serialize_string);
        self.store.put(&self.key(key), serialized, ttl).await
    }

    /// `Cache::get($key)` of an array of strings by string key: none as in [`Self::string`].
    ///
    /// # Errors
    ///
    /// Fails when the table can't be read.
    pub async fn string_map(&self, key: &str) -> laravel::Result<Option<Vec<(String, String)>>> {
        Ok(self
            .store
            .get(&self.key(key))
            .await?
            .as_deref()
            .and_then(unserialize_string_map))
    }

    /// `Cache::put($key, $values, $ttl)` of an array of strings by string key.
    ///
    /// # Errors
    ///
    /// Fails when the table can't be written.
    pub async fn put_string_map(&self, key: &str, values: &[(String, String)], ttl: Duration) -> laravel::Result<()> {
        self.store.put(&self.key(key), serialize_string_map(values), ttl).await
    }

    /// `Cache::get($key)` of an array by string key, whatever it nests: none as in [`Self::string`].
    ///
    /// # Errors
    ///
    /// Fails when the table can't be read.
    pub async fn array(&self, key: &str) -> laravel::Result<Option<Value>> {
        Ok(self
            .store
            .get(&self.key(key))
            .await?
            .as_deref()
            .and_then(unserialize_value)
            .filter(Value::is_object))
    }

    /// `Cache::get($key)` of a list, whatever it nests: none as in [`Self::string`].
    ///
    /// # Errors
    ///
    /// Fails when the table can't be read.
    pub async fn list(&self, key: &str) -> laravel::Result<Option<Vec<Value>>> {
        let value = self
            .store
            .get(&self.key(key))
            .await?
            .as_deref()
            .and_then(unserialize_value);

        Ok(match value {
            Some(Value::Array(values)) => Some(values),
            // How an empty list reads: PHP writes it as it writes an empty array by string key.
            Some(Value::Object(values)) if values.is_empty() => Some(Vec::new()),
            _ => None,
        })
    }

    /// `Cache::put($key, $value, $ttl)` of a list or an array by string key.
    ///
    /// # Errors
    ///
    /// Fails when the table can't be written, and on a value [`serialize_value`] doesn't write.
    pub async fn put_array(&self, key: &str, value: &Value, ttl: Duration) -> laravel::Result<()> {
        let serialized = serialize_value(value)
            .ok_or_else(|| laravel::Error::msg(format!("the cache value `{key}` has no PHP serialization")))?;
        self.store.put(&self.key(key), serialized, ttl).await
    }

    /// `Cache::add($key, true, $ttl)`: whether this is the first to claim `key`, in either backend.
    ///
    /// # Errors
    ///
    /// Fails when the table can't be read or written.
    pub async fn claim(&self, key: &str, ttl: Duration) -> laravel::Result<bool> {
        self.store.add(&self.key(key), "b:1;".to_owned(), ttl).await
    }

    /// `Cache::forget($key)` of a claim, so that `key` can be claimed again.
    ///
    /// # Errors
    ///
    /// Fails when the table can't be written.
    pub async fn release(&self, key: &str) -> laravel::Result<()> {
        self.store.forget(&self.key(key)).await.map(|_| ())
    }

    fn key(&self, key: &str) -> String {
        format!("{}{key}", self.prefix)
    }
}

impl Store for DatabaseCache {
    async fn get(&self, key: &str) -> laravel::Result<Option<String>> {
        let row: Option<(String, i64)> = self
            .values()
            .filter(col("key").eq(key))
            .select(["value", "expiration"])
            .first()
            .await?;

        Ok(row.and_then(|(value, expiration)| (expiration > now()).then_some(value)))
    }

    async fn put(&self, key: &str, value: String, ttl: Duration) -> laravel::Result<()> {
        self.put_many(vec![(key.to_owned(), value)], ttl).await
    }

    /// `DatabaseStore::add`, but an expired row is taken over as PHP's `DatabaseLock` does, in one
    /// statement that only the first of several requests matches. PHP deletes it and inserts
    /// another, which MySQL ends in a deadlock when a burst finds a rate limit expired. An insert can
    /// still meet a delete or a rollback of the same key, and is tried again as that lock's is.
    async fn add(&self, key: &str, value: String, ttl: Duration) -> laravel::Result<bool> {
        let values = self.values();
        let expires: Option<i64> = values.clone().filter(col("key").eq(key)).value("expiration").await?;
        match expires {
            Some(expiration) if expiration > now() => return Ok(false),
            Some(_) => {
                let taken_over = values
                    .clone()
                    .filter(col("key").eq(key) & col("expiration").le(now()))
                    .update(values! { value: value.as_str(), expiration: expiration(ttl) })
                    .await?;
                if taken_over > 0 {
                    return Ok(true);
                }
            }
            None => {}
        }
        let row = values! { key: key, value: value, expiration: expiration(ttl) };
        let inserted = self
            .connection()?
            .transaction_with_attempts(ATTEMPTS, async |_| values.insert_or_ignore(row).await)
            .await?;

        Ok(inserted > 0)
    }

    async fn increment(&self, key: &str, by: i64) -> laravel::Result<Option<i64>> {
        let values = self.values().filter(col("key").eq(key));
        self.connection()?
            .transaction_with_attempts(ATTEMPTS, async |_| {
                let row: Option<(String, i64)> = values
                    .clone()
                    .select(["value", "expiration"])
                    .lock_for_update()
                    .first()
                    .await?;
                let Some((current, _)) = row.filter(|(_, expires)| *expires > now()) else {
                    return Ok(None);
                };

                let value = current
                    .trim()
                    .parse::<i64>()
                    .ok()
                    .and_then(|current| current.checked_add(by))
                    .ok_or_else(|| laravel::Error::msg(format!("the cache value `{key}` isn't an integer")))?;
                if by != 0 {
                    values.clone().update(values! { value: value.to_string() }).await?;
                }

                Ok(Some(value))
            })
            .await
    }

    async fn forget(&self, key: &str) -> laravel::Result<bool> {
        let values = self.values().filter(col("key").eq(key));
        let removed = values.clone().filter(col("expiration").gt(now())).delete().await?;
        values.delete().await?;

        Ok(removed > 0)
    }

    async fn flush(&self) -> laravel::Result<()> {
        self.values().delete().await?;

        Ok(())
    }

    async fn compare_and_swap(
        &self,
        key: &str,
        current: Option<&str>,
        new: String,
        ttl: Duration,
    ) -> laravel::Result<bool> {
        let Some(current) = current else {
            return self.add(key, new, ttl).await;
        };

        let swapped = self
            .values()
            .filter(col("key").eq(key) & col("value").eq(current) & col("expiration").gt(now()))
            .update(values! { value: new, expiration: expiration(ttl) })
            .await?;

        Ok(swapped > 0)
    }

    async fn touch(&self, key: &str, ttl: Duration) -> laravel::Result<bool> {
        let touched = self
            .values()
            .filter(col("key").eq(key) & col("expiration").gt(now()))
            .update(values! { expiration: expiration(ttl) })
            .await?;

        Ok(touched > 0)
    }

    async fn many(&self, keys: &[String]) -> laravel::Result<Vec<Option<String>>> {
        if keys.is_empty() {
            return Ok(Vec::new());
        }

        let now = now();
        let rows: Vec<(String, String, i64)> = self
            .values()
            .select(["key", "value", "expiration"])
            .filter(col("key").is_in(keys))
            .get()
            .await?;
        let found: HashMap<String, String> = rows
            .into_iter()
            .filter(|(_, _, expiration)| *expiration > now)
            .map(|(key, value, _)| (key, value))
            .collect();

        Ok(keys.iter().map(|key| found.get(key).cloned()).collect())
    }

    async fn put_many(&self, values: Vec<(String, String)>, ttl: Duration) -> laravel::Result<()> {
        // One statement can't change a row twice, so a repeated key keeps its last value.
        let unique: BTreeMap<String, String> = values.into_iter().collect();
        let expiration = expiration(ttl);
        let rows: Vec<Values> = unique
            .into_iter()
            .map(|(key, value)| values! { key: key, value: value, expiration: expiration })
            .collect();
        self.values().upsert(rows, ["key"], ["value", "expiration"]).await?;

        Ok(())
    }

    async fn prune(&self) -> laravel::Result<bool> {
        let now = now();
        self.values().filter(col("expiration").le(now)).delete().await?;
        self.locks()?.filter(col("expiration").le(now)).delete().await?;

        Ok(true)
    }

    /// `DatabaseLock::acquire`: insert the lock, or take it over once it has expired. As in PHP, an
    /// insert that fails has not acquired it: MySQL ends all but one of the inserts that meet over a
    /// lock being released in a deadlock, and the request they come from has to go on. Unlike PHP, it
    /// tries again first: to the scheduler, a lock not acquired is a task another worker runs.
    async fn acquire_lock(&self, name: &str, owner: &str, ttl: Duration) -> laravel::Result<bool> {
        let locks = self.locks()?;
        let expiration = expiration(ttl);
        let mut inserted = 0;
        for _ in 0..ATTEMPTS {
            let row = values! { key: name, owner: owner, expiration: expiration };
            if let Ok(rows) = locks.insert_or_ignore(row).await {
                inserted = rows;
                break;
            }
        }

        Ok(inserted > 0
            || locks
                .filter(col("key").eq(name) & col("expiration").le(now()))
                .update(values! { owner: owner, expiration: expiration })
                .await?
                > 0)
    }

    async fn release_lock(&self, name: &str, owner: &str) -> laravel::Result<bool> {
        let released = self
            .locks()?
            .filter(col("key").eq(name) & col("owner").eq(owner))
            .delete()
            .await?;

        Ok(released > 0)
    }

    async fn force_release_lock(&self, name: &str) -> laravel::Result<()> {
        self.locks()?.filter(col("key").eq(name)).delete().await?;

        Ok(())
    }

    async fn refresh_lock(&self, name: &str, owner: &str, ttl: Duration) -> laravel::Result<bool> {
        let refreshed = self
            .locks()?
            .filter(col("key").eq(name) & col("owner").eq(owner) & col("expiration").gt(now()))
            .update(values! { expiration: expiration(ttl) })
            .await?;

        Ok(refreshed > 0)
    }

    async fn lock_owner(&self, name: &str) -> laravel::Result<Option<String>> {
        self.locks()?
            .filter(col("key").eq(name) & col("expiration").gt(now()))
            .use_write_connection()
            .value("owner")
            .await
    }
}

fn now() -> i64 {
    laravel::now().timestamp().as_second()
}

/// When a value or lock written now with `ttl` expires, in whole Unix seconds rounded up, so a
/// sub-second lifetime doesn't expire on the spot.
fn expiration(ttl: Duration) -> i64 {
    let seconds = ttl.as_secs().saturating_add(u64::from(ttl.subsec_nanos() > 0));

    now()
        .saturating_add(i64::try_from(seconds).unwrap_or(i64::MAX))
        .min(MAX_EXPIRATION)
}
