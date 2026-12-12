use laravel::config::{Env, Section};

/// The proxies whose `X-Forwarded-*` headers describe the client (`bootstrap/app.php`).
#[derive(Clone, Debug, Section)]
pub struct Proxies {
    /// `TRUSTED_PROXIES`, comma-separated, or whichever proxy calls the app (`*`) when it's unset.
    #[env(with = trusted_from_env, default = vec!["*".to_owned()])]
    pub trusted: Vec<String>,
}

fn trusted_from_env(env: &Env) -> Option<Vec<String>> {
    let proxies = env.get::<String>("TRUSTED_PROXIES")?;

    Some(proxies.split(',').map(|proxy| proxy.trim().to_owned()).collect())
}
