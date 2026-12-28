/// Where the built assets are served from: `app.asset_url`.
#[derive(Clone, Debug)]
pub struct Assets {
    /// `app.asset_url`, empty when the assets are served by the app itself.
    pub url: String,
}

impl Assets {
    /// Laravel's `env('ASSET_URL')`.
    #[must_use]
    pub fn from_env_values(env: &crate::config::env_values::EnvValues) -> Self {
        Self {
            url: env.get("ASSET_URL").map(|url| url.to_text()).unwrap_or_default(),
        }
    }
}
