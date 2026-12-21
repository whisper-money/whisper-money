use laravel::config::{Env, Section};

use crate::parity;

/// The accounts the PHP app's `config/app.php` names: the shared demo and press logins, whose
/// credentials are public, and the admins.
#[derive(Clone, Debug, Section)]
pub struct Accounts {
    /// `app.demo.enabled`.
    #[env("DEMO_ENABLED", default = true)]
    pub demo_enabled: bool,
    /// `app.demo.email`.
    #[env("DEMO_EMAIL", default = "demo@whisper.money")]
    pub demo_email: String,
    /// `app.demo.password`, public by design: the login page prefills it.
    #[env("DEMO_PASSWORD", default = "demo")]
    pub demo_password: String,
    /// `app.press.email`: the press login, and the account `email:monthly-summary-preview` builds
    /// from by default. Read through [`Accounts::current`], where a PHP test may set it.
    // @parity config:app.press.email
    #[env("PRESS_EMAIL", default = "prensa@whisper.money")]
    pub press_email: String,
    /// `app.press.password`, public by design: it goes out in the press email.
    #[env("PRESS_PASSWORD", default = "123456789")]
    pub press_password: String,
    /// `app.review.email`: the app-store reviewer's login, which no newsletter goes to.
    // @parity config:app.review.email
    #[env("REVIEW_EMAIL", default = "openai-review@whisper.money")]
    pub review_email: String,
    /// `app.review.password`: not public, so only the environment sets it, and the daily reset
    /// skips the account until it does.
    #[env("REVIEW_PASSWORD")]
    pub review_password: Option<String>,
    /// `app.admin_email`: the admins' addresses, comma-separated, trimmed and lowercased.
    #[env(with = admin_emails_from_env, default = Vec::new())]
    pub admin_emails: Vec<String>,
}

fn admin_emails_from_env(env: &Env) -> Option<Vec<String>> {
    Some(parse_admin_emails(&env.get::<String>("ADMIN_EMAIL")?))
}

fn parse_admin_emails(emails: &str) -> Vec<String> {
    emails
        .split(',')
        .map(|email| email.trim().to_lowercase())
        .filter(|email| !email.is_empty())
        .collect()
}

impl Accounts {
    /// The addresses of the shared accounts, the demo and the press one, leaving out an unset one:
    /// `User::sharedAccountEmails()`.
    #[must_use]
    pub fn shared_account_emails(&self) -> Vec<String> {
        [&self.demo_email, &self.press_email]
            .into_iter()
            .filter(|email| !email.is_empty())
            .cloned()
            .collect()
    }

    /// The section as the request sees it: with a PHP test's overrides, when the test hooks are on.
    ///
    /// # Errors
    ///
    /// Fails when an override doesn't deserialize.
    pub async fn current() -> laravel::Result<Self> {
        let env = laravel::config().section::<Self>().clone();
        let admin_emails =
            parity::config::<Option<String>>("app.admin_email", || Some(env.admin_emails.join(","))).await?;

        Ok(Self {
            demo_enabled: parity::config("app.demo.enabled", || env.demo_enabled).await?,
            demo_email: parity::config("app.demo.email", || env.demo_email.clone()).await?,
            demo_password: parity::config("app.demo.password", || env.demo_password.clone()).await?,
            press_email: parity::config("app.press.email", || env.press_email.clone()).await?,
            // A PHP test may null it, which reads as an unset password.
            press_password: parity::config("app.press.password", || Some(env.press_password.clone()))
                .await?
                .unwrap_or_default(),
            review_email: parity::config("app.review.email", || env.review_email.clone()).await?,
            review_password: parity::config("app.review.password", || env.review_password.clone()).await?,
            admin_emails: parse_admin_emails(admin_emails.as_deref().unwrap_or_default()),
        })
    }
}
