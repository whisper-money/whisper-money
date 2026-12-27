use laravel::config::Section;
use laravel::config::redis::{ConnectionConfig, Redis};
use laravel::config::{self, Env};

use crate::config::cache::slug;
use crate::config::php_env::PhpEnv;

/// `config/database.php`'s `redis` connections, from the same variables as PHP: `REDIS_URL` as the
/// framework reads it, or else `REDIS_HOST`, `REDIS_PORT`, `REDIS_USERNAME` and `REDIS_PASSWORD`,
/// with `REDIS_DB` for `default` and `REDIS_CACHE_DB` for `cache`.
#[config::section]
fn redis(env: &Env) -> Redis {
    if env.get::<String>("REDIS_URL").is_some_and(|url| !url.is_empty()) {
        return Redis::from_env(env);
    }

    let host = env
        .get::<String>("REDIS_HOST")
        .unwrap_or_else(|| "127.0.0.1".to_owned());
    let port: u16 = env.get("REDIS_PORT").unwrap_or(6379);
    let mut server = url::Url::parse(&format!("redis://{host}:{port}"))
        .unwrap_or_else(|_| url::Url::parse("redis://127.0.0.1:6379").expect("a URL"));
    let filled = |name: &str| env.get::<String>(name).filter(|value| !value.is_empty());
    if let Some(username) = filled("REDIS_USERNAME") {
        let _ = server.set_username(&username);
    }
    if let Some(password) = filled("REDIS_PASSWORD") {
        let _ = server.set_password(Some(&password));
    }
    let server = server.as_str().trim_end_matches('/').to_owned();

    let mut redis = Redis::default();
    redis
        .add_connection(
            "default",
            ConnectionConfig::new(&server).database(env.get("REDIS_DB").unwrap_or(0)),
        )
        .add_connection(
            "cache",
            ConnectionConfig::new(&server).database(env.get("REDIS_CACHE_DB").unwrap_or(1)),
        );

    redis
}

/// `database.redis.options.prefix`: what phpredis puts before every key of PHP's,
/// `Str::slug(APP_NAME).'-database-'` unless `REDIS_PREFIX` says otherwise.
#[derive(Clone, Debug, Section)]
pub struct RedisKeys {
    pub prefix: String,
}

impl RedisKeys {
    #[must_use]
    pub fn from_php_env(env: &PhpEnv) -> Self {
        let name = env.value("APP_NAME", "laravel").to_text();

        Self {
            prefix: env
                .value("REDIS_PREFIX", format!("{}-database-", slug(&name)).as_str())
                .to_text(),
        }
    }
}

#[cfg(test)]
mod tests {
    use laravel::config::Env;
    use laravel::config::redis::{Redis, Source};

    use super::{RedisKeys, redis};
    use crate::config::php_env::PhpEnv;

    fn connections(vars: &[(&str, &str)]) -> Vec<(String, String, Option<u32>)> {
        let env: Env = vars.iter().copied().collect();
        let Redis { connections, .. } = redis(&env);

        connections
            .into_iter()
            .map(|(name, connection)| match connection.source {
                Source::Url(url) => (name, url, connection.database),
                _ => unreachable!("no cluster"),
            })
            .collect()
    }

    #[test]
    fn the_connections_read_phps_host_variables() {
        let read = connections(&[
            ("REDIS_HOST", "redis.internal"),
            ("REDIS_PORT", "6380"),
            ("REDIS_PASSWORD", "p@ss word"),
            ("REDIS_DB", "2"),
            ("REDIS_CACHE_DB", "3"),
        ]);

        assert_eq!(
            read,
            [
                (
                    "cache".to_owned(),
                    "redis://:p%40ss%20word@redis.internal:6380".to_owned(),
                    Some(3)
                ),
                (
                    "default".to_owned(),
                    "redis://:p%40ss%20word@redis.internal:6380".to_owned(),
                    Some(2)
                ),
            ]
        );
    }

    #[test]
    fn unset_they_are_phps_defaults_and_a_url_replaces_them() {
        assert_eq!(
            connections(&[])[1],
            ("default".to_owned(), "redis://127.0.0.1:6379".to_owned(), Some(0))
        );
        let url = connections(&[
            ("REDIS_URL", "rediss://app:secret@cloud:6379"),
            ("REDIS_HOST", "ignored"),
        ]);
        assert_eq!(url[1].1, "rediss://app:secret@cloud:6379");
    }

    #[test]
    fn the_prefix_is_phps() {
        let named = RedisKeys::from_php_env(&PhpEnv::from_pairs(&[("APP_NAME", "Whisper Money")]));
        let set = RedisKeys::from_php_env(&PhpEnv::from_pairs(&[("REDIS_PREFIX", "")]));

        assert_eq!(named.prefix, "whisper-money-database-");
        assert_eq!(set.prefix, "");
    }
}
