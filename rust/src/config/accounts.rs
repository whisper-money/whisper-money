use laravel::config::Section;

use crate::config::env_values::{EnvValues, Value};
use crate::parity;
use crate::support::strings;

/// The accounts the PHP app's `config/app.php` names: the shared demo and press logins, whose
/// credentials are public, and the admins.
#[derive(Clone, Debug, Section)]
pub struct Accounts {
    /// `app.demo.enabled`.
    // @parity config:app.demo.enabled
    pub demo_enabled: bool,
    /// `app.demo.email`.
    // @parity config:app.demo.email
    pub demo_email: String,
    /// `app.demo.password`, public by design: the login page prefills it.
    // @parity config:app.demo.password
    pub demo_password: String,
    /// `app.press.email`: the press login, and the account `email:monthly-summary-preview` builds
    /// from by default. Read through [`Accounts::current`], where a PHP test may set it.
    // @parity config:app.press.email
    pub press_email: String,
    /// `app.press.password`: only the environment sets it, and the daily reset skips the account
    /// until it does.
    pub press_password: Option<String>,
    /// `app.review.email`: the app-store reviewer's login, which no newsletter goes to.
    // @parity config:app.review.email
    pub review_email: String,
    /// `app.review.password`: not public, so only the environment sets it, and the daily reset
    /// skips the account until it does.
    pub review_password: Option<String>,
    /// `app.admin_email`: the admins' addresses, comma-separated, trimmed and lowercased.
    // @parity config:app.admin_email
    pub admin_emails: Vec<String>,
}

/// `User::adminEmails()`: the addresses in `ADMIN_EMAIL`, trimmed and lowercased, blanks dropped.
pub fn parse_admin_emails(emails: &str) -> Vec<String> {
    emails
        .split(',')
        .map(|email| strings::trim(email).to_lowercase())
        // A bare `filter()`: PHP drops "0" too.
        .filter(|email| !email.is_empty() && email != "0")
        .collect()
}

impl Accounts {
    /// `config/app.php`'s accounts. `app.demo.enabled` is read for its truth, as PHP tests it.
    #[must_use]
    pub fn from_env_values(env: &EnvValues) -> Self {
        Self {
            demo_enabled: env.value("DEMO_ENABLED", true).to_bool(),
            demo_email: env.value("DEMO_EMAIL", "demo@whisper.money").to_text(),
            demo_password: env.value("DEMO_PASSWORD", "demo").to_text(),
            press_email: env.value("PRESS_EMAIL", "prensa@whisper.money").to_text(),
            press_password: env
                .get("PRESS_PASSWORD")
                .and_then(|password| password.to_optional_text()),
            review_email: env.value("REVIEW_EMAIL", "openai-review@whisper.money").to_text(),
            review_password: env
                .get("REVIEW_PASSWORD")
                .and_then(|password| password.to_optional_text()),
            admin_emails: parse_admin_emails(&env.value("ADMIN_EMAIL", Value::Null).to_text()),
        }
    }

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
            demo_email: text("app.demo.email", &env.demo_email).await?,
            demo_password: text("app.demo.password", &env.demo_password).await?,
            press_email: text("app.press.email", &env.press_email).await?,
            press_password: parity::config("app.press.password", || env.press_password.clone()).await?,
            review_email: text("app.review.email", &env.review_email).await?,
            review_password: parity::config("app.review.password", || env.review_password.clone()).await?,
            admin_emails: parse_admin_emails(admin_emails.as_deref().unwrap_or_default()),
        })
    }
}

/// A string setting, which a PHP test may null: PHP reads it through `(string)`, so null is empty.
async fn text(key: &'static str, default: &str) -> laravel::Result<String> {
    Ok(parity::config(key, || Some(default.to_owned()))
        .await?
        .unwrap_or_default())
}
