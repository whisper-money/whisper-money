use laravel::config::database::{ConnectionConfig, Database, MySqlOptions};
use laravel::config::{self, Env};

/// The connection the PHP app uses, named after its schema dump (`rust/database/schema/mysql-schema.sql`).
const CONNECTION: &str = "mysql";

/// Reads the same `DB_*` variables as the PHP app, so both connect to the same MySQL database.
/// `DATABASE_URL`, when set, replaces them. `PROD_DB_URL` is the read-only `prod` connection of
/// `agent:db --prod`.
#[config::section]
fn database(env: &Env) -> Database {
    let mut database = Database {
        default: CONNECTION.to_owned(),
        ..Database::default()
    };
    database
        .add_connection(CONNECTION, ConnectionConfig::mysql(mysql_options(env)))
        .apply_env(env);
    if let Some(url) = env.get::<String>("PROD_DB_URL").filter(|url| !url.is_empty()) {
        database.add_connection("prod", ConnectionConfig::new(url));
    }

    database
}

fn mysql_options(env: &Env) -> MySqlOptions {
    let mut options = MySqlOptions::new()
        .host(env.get::<String>("DB_HOST").unwrap_or_else(|| "127.0.0.1".to_owned()))
        .port(env.get("DB_PORT").unwrap_or(3306))
        .username(env.get::<String>("DB_USERNAME").unwrap_or_else(|| "root".to_owned()))
        .database(
            env.get::<String>("DB_DATABASE")
                .unwrap_or_else(|| "whisper_money".to_owned()),
        );

    if let Some(password) = env.get::<String>("DB_PASSWORD").filter(|password| !password.is_empty()) {
        options = options.password(password);
    }

    options
}
