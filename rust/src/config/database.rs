use std::str::FromStr;

use laravel::config::database::{ConnectionConfig, Database, MySqlOptions};
use laravel::config::{self, Env};

/// The connection the PHP app uses, named after its schema dump (`rust/database/schema/mysql-schema.sql`).
const CONNECTION: &str = "mysql";

/// `DB_CONNECTION`, PHP's `database.default`: the connection `agent:db` and `forecast:backtest`
/// read without `--prod` or `--connection`. It is `mysql` wherever the app runs, and the only one
/// Rust has, so naming another refuses to start where PHP would have switched to it. Left unset it
/// is `mysql` too, where PHP falls back to a `sqlite` file that no environment of the app uses.
struct DefaultConnection;

impl FromStr for DefaultConnection {
    type Err = String;

    fn from_str(name: &str) -> Result<Self, Self::Err> {
        if name == CONNECTION {
            Ok(Self)
        } else {
            Err(format!("`{name}` isn't one of: {CONNECTION}"))
        }
    }
}

/// Reads the same `DB_*` variables as the PHP app, so both connect to the same MySQL database.
/// `DATABASE_URL`, when set, replaces them. `PROD_DB_URL` is the read-only `prod` connection of
/// `agent:db --prod`.
#[config::section]
fn database(env: &Env) -> Database {
    // @parity config:database.default
    env.get::<DefaultConnection>("DB_CONNECTION");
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

#[cfg(test)]
mod tests {
    use laravel::config::Env;

    use super::database;

    fn problems(connection: &str) -> String {
        let env: Env = [("DB_CONNECTION", connection)].into_iter().collect();
        database(&env);

        env.validate().err().map(|error| error.to_string()).unwrap_or_default()
    }

    #[test]
    fn the_default_connection_is_the_one_php_names() {
        assert_eq!(problems("mysql"), "");
        assert!(
            problems("sqlite")
                .contains("`DB_CONNECTION` is set to `sqlite`, which is invalid: `sqlite` isn't one of: mysql"),
            "{}",
            problems("sqlite")
        );
    }
}
