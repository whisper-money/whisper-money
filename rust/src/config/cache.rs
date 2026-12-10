use laravel::config::cache::{Cache, StoreConfig};
use laravel::config::{self, Env};

use crate::support::php_cache::Settings;

/// The driver of the `database` store: PHP's `cache` and `cache_locks` tables.
pub const PHP_DATABASE_DRIVER: &str = "php-database";

/// `config/cache.php`: the `database` store keeps PHP's tables and variables.
#[config::section]
fn cache(env: &Env) -> Cache {
    let mut cache = Cache::from_env(env);
    cache.add_store(
        "database",
        StoreConfig::custom(PHP_DATABASE_DRIVER).settings(Settings {
            connection: env.get("DB_CACHE_CONNECTION"),
            table: env.get("DB_CACHE_TABLE").unwrap_or_else(|| "cache".to_owned()),
            lock_connection: env.get("DB_CACHE_LOCK_CONNECTION"),
            lock_table: env
                .get("DB_CACHE_LOCK_TABLE")
                .unwrap_or_else(|| "cache_locks".to_owned()),
        }),
    );

    cache
}
