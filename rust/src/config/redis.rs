use laravel::config::Section;
use laravel::config::redis::{ConnectionConfig, Redis};
use laravel::config::{self, Env};

use crate::config::env_values::EnvValues;
use crate::support::strings::slug;

/// `config/database.php`'s `redis` connections, from the same variables as PHP: `REDIS_URL` as the
/// framework reads it, or else `REDIS_HOST`, `REDIS_PORT`, `REDIS_USERNAME` and `REDIS_PASSWORD`,
/// with `REDIS_DB` for `default` and `REDIS_CACHE_DB` for `cache`. As in PHP, `null` and an empty
/// value are unset: `REDIS_PASSWORD=null` connects without a password.
#[config::section]
fn redis(env: &Env) -> Redis {
    let values = EnvValues::new(env);
    let filled = |name: &str| {
        values
            .get(name)
            .and_then(|value| value.to_optional_text())
            .filter(|value| !value.is_empty())
    };
    if filled("REDIS_URL").is_some() {
        return Redis::from_env(env);
    }

    let server = server_url(
        &filled("REDIS_HOST").unwrap_or_else(|| "127.0.0.1".to_owned()),
        &filled("REDIS_PORT").unwrap_or_else(|| "6379".to_owned()),
        filled("REDIS_USERNAME").as_deref(),
        filled("REDIS_PASSWORD").as_deref(),
    );
    let database = |name: &str, unset: &str| values.value(name, unset).to_int_as(0, u32::MAX);

    let mut redis = Redis::default();
    redis
        .add_connection(
            "default",
            ConnectionConfig::new(&server).database(database("REDIS_DB", "0")),
        )
        .add_connection(
            "cache",
            ConnectionConfig::new(&server).database(database("REDIS_CACHE_DB", "1")),
        );

    redis
}

/// The URL of phpredis's host, port and credentials. A `tls://` host connects over TLS, as phpredis
/// does, and an IPv6 address is bracketed. The credentials are taken as they are: `%` is no escape.
///
/// # Panics
///
/// When they make no URL: the app would connect somewhere else, or sign everybody out.
fn server_url(host: &str, port: &str, username: Option<&str>, password: Option<&str>) -> String {
    let (scheme, host) = match host.strip_prefix("tls://") {
        Some(host) => ("rediss", host),
        None => ("redis", host.strip_prefix("tcp://").unwrap_or(host)),
    };
    let host = if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]")
    } else {
        host.to_owned()
    };
    let unusable =
        || -> ! { panic!("`REDIS_HOST`, `REDIS_PORT` and the credentials make no Redis URL: `{host}:{port}`") };
    let mut url = url::Url::parse(&format!("{scheme}://{host}:{port}")).unwrap_or_else(|_| unusable());
    if let Some(username) = username {
        url.set_username(&username.replace('%', "%25"))
            .unwrap_or_else(|()| unusable());
    }
    if let Some(password) = password {
        url.set_password(Some(&password.replace('%', "%25")))
            .unwrap_or_else(|()| unusable());
    }

    url.as_str().trim_end_matches('/').to_owned()
}

/// `database.redis.options.prefix`: what phpredis puts before every key of PHP's,
/// `Str::slug(APP_NAME).'-database-'` unless `REDIS_PREFIX` says otherwise.
#[derive(Clone, Debug, Section)]
pub struct RedisKeys {
    pub prefix: String,
}

impl RedisKeys {
    #[must_use]
    pub fn from_env_values(env: &EnvValues) -> Self {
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

    use super::{RedisKeys, redis, server_url};
    use crate::config::env_values::EnvValues;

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
    fn the_connections_read_the_host_variables() {
        let read = connections(&[
            ("REDIS_HOST", "redis.internal"),
            ("REDIS_PORT", "6380"),
            ("REDIS_PASSWORD", "p@ss word"),
            ("REDIS_USERNAME", "null"),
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
    fn unset_they_are_the_defaults_and_a_url_replaces_them() {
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
    fn phpredis_hosts_and_raw_credentials_make_the_url() {
        assert_eq!(server_url("tls://cloud", "6380", None, None), "rediss://cloud:6380");
        assert_eq!(server_url("::1", "6379", None, None), "redis://[::1]:6379");
        let url = server_url("redis", "6379", Some("app"), Some("a%41b"));
        let info = laravel::redis::client::IntoConnectionInfo::into_connection_info(url.as_str()).expect("a URL");
        assert_eq!(info.redis_settings().password(), Some("a%41b"));
        assert_eq!(info.redis_settings().username(), Some("app"));
    }

    #[test]
    fn the_prefix_is_the_app_names_slug() {
        let named = RedisKeys::from_env_values(&EnvValues::from_pairs(&[("APP_NAME", "Whisper Money")]));
        let set = RedisKeys::from_env_values(&EnvValues::from_pairs(&[("REDIS_PREFIX", "")]));

        assert_eq!(named.prefix, "whisper-money-database-");
        assert_eq!(set.prefix, "");
    }
}
