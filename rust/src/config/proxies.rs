use crate::config::php_env::{PhpEnv, Value};

/// The proxies whose `X-Forwarded-*` headers describe the client (`bootstrap/app.php`).
#[derive(Clone, Debug)]
pub struct Proxies {
    /// `TRUSTED_PROXIES`, comma-separated and trimmed, or whichever proxy calls the app (`*`) when
    /// it isn't a string. A blank one is a single empty address, which trusts no proxy.
    pub trusted: Vec<String>,
}

impl Proxies {
    /// `is_string($trustedProxies) ? array_map('trim', explode(',', $trustedProxies)) : '*'`.
    #[must_use]
    pub fn from_php_env(env: &PhpEnv) -> Self {
        let trusted = match env.get("TRUSTED_PROXIES") {
            Some(Value::Text(proxies)) => proxies
                .split(',')
                .map(|proxy| crate::support::php_str::trim(proxy).to_owned())
                .collect(),
            _ => vec!["*".to_owned()],
        };

        Self { trusted }
    }
}
