use sentry::types::Dsn;

use crate::config::env_values::{EnvValues, Value};

/// The PHP app's `config/sentry.php`, as far as the Rust SDK has the option. It has no profiler
/// (`SENTRY_PROFILES_SAMPLE_RATE`), and `SENTRY_SEND_DEFAULT_PII`, which production leaves off, is
/// not read: what PHP only sends with it on is never sent.
#[derive(Clone, Debug)]
pub struct Sentry {
    /// Set in production only: without one nothing is recorded or sent.
    pub dsn: Option<Dsn>,
    pub release: Option<String>,
    /// `SENTRY_ENVIRONMENT`, or the app's environment when that is empty (`app()->environment()`).
    pub environment: String,
    /// The share of errors sent, from 0 to 1.
    pub sample_rate: f32,
    /// The share of requests and jobs traced, from 0 to 1.
    pub traces_sample_rate: f32,
    /// Sends the log lines too: PHP's `sentry_logs` channel, which it also lists in `LOG_STACK`.
    /// Only a boolean `true` turns it on, as the SDK takes no other type.
    pub enable_logs: bool,
}

impl Sentry {
    /// `sentry.dsn`: in production only, and none when empty. PHP's SDK refuses to start on one it
    /// can't parse, which [`crate::config::env_values::apply`] answers by stopping the app.
    ///
    /// # Errors
    ///
    /// Fails with the DSN when it isn't one.
    pub fn dsn(env: &EnvValues) -> Result<Option<Dsn>, String> {
        if env.get("APP_ENV") != Some(Value::Text("production".to_owned())) {
            return Ok(None);
        }

        match env
            .first("SENTRY_LARAVEL_DSN", "SENTRY_DSN", Value::Null)
            .to_truthy_text()
        {
            Some(dsn) => dsn.parse().map(Some).map_err(|_| dsn),
            None => Ok(None),
        }
    }

    /// `config/sentry.php`.
    #[must_use]
    pub fn from_env_values(env: &EnvValues) -> Self {
        let rate = |name: &str, unset: f32| match env.value(name, Value::Null) {
            Value::Null => unset,
            #[allow(clippy::cast_possible_truncation)]
            rate => rate.to_float() as f32,
        };
        let environment = env.value("SENTRY_ENVIRONMENT", Value::Null);

        Self {
            dsn: Self::dsn(env).ok().flatten(),
            release: env.value("SENTRY_RELEASE", Value::Null).to_optional_text(),
            environment: if environment.to_bool() {
                environment.to_text()
            } else {
                env.value("APP_ENV", "production").to_text()
            },
            sample_rate: rate("SENTRY_SAMPLE_RATE", 1.0),
            traces_sample_rate: rate("SENTRY_TRACES_SAMPLE_RATE", 0.0),
            enable_logs: env.value("SENTRY_ENABLE_LOGS", false) == Value::Bool(true),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::Sentry;
    use crate::config::env_values::EnvValues;

    fn read(variables: &[(&str, &str)]) -> Sentry {
        let vars: HashMap<String, String> = variables
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect();

        Sentry::from_env_values(&EnvValues::from_vars(vars))
    }

    #[test]
    fn there_is_a_dsn_only_in_production() {
        let dsn =
            |app_env: &str, name: &str| read(&[("APP_ENV", app_env), (name, "https://public@sentry.invalid/1")]).dsn;

        assert!(dsn("production", "SENTRY_LARAVEL_DSN").is_some());
        assert!(dsn("production", "SENTRY_DSN").is_some());
        assert!(dsn("production", "ANOTHER").is_none());
        assert!(dsn("staging", "SENTRY_LARAVEL_DSN").is_none());
        assert!(dsn("local", "SENTRY_DSN").is_none());
        // `env('SENTRY_LARAVEL_DSN', env('SENTRY_DSN'))`: a blank first one is the one used.
        assert!(
            read(&[
                ("APP_ENV", "production"),
                ("SENTRY_LARAVEL_DSN", ""),
                ("SENTRY_DSN", "https://public@sentry.invalid/1"),
            ])
            .dsn
            .is_none()
        );
        assert_eq!(
            Sentry::dsn(&EnvValues::from_pairs(&[
                ("APP_ENV", "production"),
                ("SENTRY_DSN", "abc")
            ])),
            Err("abc".to_owned())
        );
    }

    #[test]
    fn the_rates_and_switches_are_cast_as_php_casts_them() {
        let unset = read(&[("APP_ENV", "staging")]);
        assert!((unset.sample_rate - 1.0).abs() < f32::EPSILON);
        assert!(unset.traces_sample_rate.abs() < f32::EPSILON);
        assert_eq!(unset.environment, "staging");
        assert!(!unset.enable_logs);

        let set = read(&[
            ("SENTRY_SAMPLE_RATE", ""),
            ("SENTRY_TRACES_SAMPLE_RATE", "0.25abc"),
            ("SENTRY_ENVIRONMENT", "0"),
            ("SENTRY_ENABLE_LOGS", "(true)"),
        ]);
        assert!(set.sample_rate.abs() < f32::EPSILON);
        assert!((set.traces_sample_rate - 0.25).abs() < f32::EPSILON);
        assert_eq!(set.environment, "production");
        assert!(set.enable_logs);
        assert!(!read(&[("SENTRY_ENABLE_LOGS", "1")]).enable_logs);
    }
}
