use laravel::config::cache::{Cache, StoreConfig};
use laravel::config::{self, Env};

use crate::support::php_cache::Settings;

/// The driver of the `database` store: PHP's `cache` and `cache_locks` tables.
pub const PHP_DATABASE_DRIVER: &str = "php-database";

/// `config/cache.php`: the `database` store keeps PHP's tables and variables, and keys carry PHP's
/// prefix (`Str::slug(APP_NAME).'-cache-'`), so a lock one backend holds is the one the other sees.
#[config::section]
fn cache(env: &Env) -> Cache {
    let mut cache = Cache::from_env(env);
    cache.prefix = env.get("CACHE_PREFIX").unwrap_or_else(|| {
        let name = env.get::<String>("APP_NAME").unwrap_or_else(|| "laravel".to_owned());
        format!("{}-cache-", slug(&name))
    });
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

/// `Str::slug` for an app name: lowercase letters and digits, every run of spaces, dashes and
/// underscores one `-`, anything else dropped.
pub(crate) fn slug(name: &str) -> String {
    let words: Vec<String> = name
        .split(|c: char| c.is_whitespace() || c == '-' || c == '_')
        .map(|word| {
            word.chars()
                .filter(char::is_ascii_alphanumeric)
                .collect::<String>()
                .to_lowercase()
        })
        .filter(|word| !word.is_empty())
        .collect();

    words.join("-")
}
