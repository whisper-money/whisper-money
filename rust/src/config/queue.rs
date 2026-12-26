use std::time::Duration;

use laravel::config::queue::{ConnectionConfig, FailedJobs, Queue};
use laravel::config::{self, Env};

use crate::queue::php_database::Settings;

/// The driver of the `database` connection: PHP's `jobs` and `failed_jobs` tables.
pub const PHP_DATABASE_DRIVER: &str = "php-database";

/// `config/queue.php`: the `database` connection keeps PHP's tables and variables, including
/// `DB_QUEUE_RETRY_AFTER`. The worker writes failed jobs itself, through the driver, because the
/// framework's failed-jobs store expects other columns.
#[config::section]
fn queue(env: &Env) -> Queue {
    let mut queue = Queue::from_env(env);
    queue.add_connection(
        "database",
        ConnectionConfig::custom(PHP_DATABASE_DRIVER)
            .queue(env.get::<String>("DB_QUEUE").unwrap_or_else(|| "default".to_owned()))
            .settings(Settings {
                connection: env.get("DB_QUEUE_CONNECTION"),
                table: env.get("DB_QUEUE_TABLE").unwrap_or_else(|| "jobs".to_owned()),
                prefix: env.get("DB_QUEUE_PREFIX").unwrap_or_default(),
                retry_after: Duration::from_secs(env.get("DB_QUEUE_RETRY_AFTER").unwrap_or(900)),
                failed_table: "failed_jobs".to_owned(),
            }),
    );
    queue.failed = FailedJobs::Discard;

    queue
}
