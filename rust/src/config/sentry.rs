use laravel::config::{Env, Section};
use sentry::types::Dsn;

/// The PHP app's `config/sentry.php`, as far as the Rust SDK has the option. It has no profiler
/// (`SENTRY_PROFILES_SAMPLE_RATE`), and `SENTRY_SEND_DEFAULT_PII`, which production leaves off, is
/// not read: what PHP only sends with it on is never sent.
#[derive(Clone, Debug, Section)]
pub struct Sentry {
    /// Set in production only: without one nothing is recorded or sent.
    #[env(with = dsn_from_env)]
    pub dsn: Option<Dsn>,
    #[env("SENTRY_RELEASE")]
    pub release: Option<String>,
    #[env("SENTRY_ENVIRONMENT", "APP_ENV", default = "production")]
    pub environment: String,
    /// The share of errors sent, from 0 to 1.
    #[env("SENTRY_SAMPLE_RATE", default = 1.0)]
    pub sample_rate: f32,
    /// The share of requests and jobs traced, from 0 to 1.
    #[env("SENTRY_TRACES_SAMPLE_RATE", default = 0.0)]
    pub traces_sample_rate: f32,
    /// Sends the log lines too: PHP's `sentry_logs` channel, which it also lists in `LOG_STACK`.
    #[env("SENTRY_ENABLE_LOGS", default = false)]
    pub enable_logs: bool,
}

fn dsn_from_env(env: &Env) -> Option<Dsn> {
    if env.get::<String>("APP_ENV").as_deref() != Some("production") {
        return None;
    }

    env.get("SENTRY_LARAVEL_DSN").or_else(|| env.get("SENTRY_DSN"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_is_a_dsn_only_in_production() {
        let dsn = |app_env: &str, name: &str| {
            dsn_from_env(&Env::from_iter([
                ("APP_ENV", app_env),
                (name, "https://public@sentry.invalid/1"),
            ]))
        };

        assert!(dsn("production", "SENTRY_LARAVEL_DSN").is_some());
        assert!(dsn("production", "SENTRY_DSN").is_some());
        assert!(dsn("production", "ANOTHER").is_none());
        assert!(dsn("staging", "SENTRY_LARAVEL_DSN").is_none());
        assert!(dsn("local", "SENTRY_DSN").is_none());
    }
}
