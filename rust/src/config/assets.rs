use laravel::config::Section;

/// Where the built assets are served from: `app.asset_url`.
#[derive(Clone, Debug, Section)]
pub struct Assets {
    /// `app.asset_url`, empty when the assets are served by the app itself.
    #[env("ASSET_URL", default = String::new())]
    pub url: String,
}
