use laravel::config::cache::{Cache, StoreConfig};
use laravel::config::{self, Env};

use crate::support::cache_store::Settings;

/// The driver of the `database` store ([`crate::support::cache_store`]).
pub const DATABASE_DRIVER: &str = "php-database";

/// The `database` store takes its connections and tables from variables of its own, and keys start
/// with `<slug of APP_NAME>-cache-` unless `CACHE_PREFIX` says otherwise.
#[config::section]
fn cache(env: &Env) -> Cache {
    let mut cache = Cache::from_env(env);
    cache.prefix = env.get("CACHE_PREFIX").unwrap_or_else(|| {
        let name = env.get::<String>("APP_NAME").unwrap_or_else(|| "laravel".to_owned());
        format!("{}-cache-", slug(&name))
    });
    cache.add_store(
        "database",
        StoreConfig::custom(DATABASE_DRIVER).settings(Settings {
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

/// The slug of an app name: lowercase letters and digits, every run of spaces, dashes and
/// underscores one `-`, anything else dropped.
fn slug(name: &str) -> String {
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
