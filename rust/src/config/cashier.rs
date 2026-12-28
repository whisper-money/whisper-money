use crate::config::env_values::{EnvValues, Value, is_falsy};
use crate::parity;

/// `config/cashier.php`: the key Stripe knows us by, where its API is, and how its webhooks are
/// checked. The currency is in [`crate::config::subscriptions::Subscriptions`].
///
/// `STRIPE_API_BASE` points the Rust app at a stand-in, which PHP sets in code
/// (`Cashier::$apiBaseUrl`) instead.
#[derive(Clone, Debug)]
pub struct Cashier {
    /// `cashier.key`: the one Stripe's scripts take in the browser.
    pub key: Option<String>,
    /// `cashier.secret`.
    pub secret: Option<String>,
    /// `cashier.currency_locale`: how the payment page writes its amount.
    pub currency_locale: String,
    pub api_base: String,
    /// `cashier.webhook.secret`: without one (or with a falsy one), Cashier takes any webhook
    /// unchecked.
    pub webhook_secret: Option<String>,
    /// `cashier.webhook.tolerance`: how many seconds a signature stays good for, or 0 for ever. PHP
    /// hands Stripe the value, which compares a boolean or a non-numeric string so that no
    /// signature expires: 0.
    pub webhook_tolerance: i64,
}

impl Cashier {
    /// `config/cashier.php`, and the Rust app's own `STRIPE_API_BASE`.
    #[must_use]
    pub fn from_env_values(env: &EnvValues) -> Self {
        Self {
            key: env
                .value("STRIPE_KEY", "")
                .to_optional_text()
                .filter(|key| !key.is_empty()),
            secret: env
                .value("STRIPE_SECRET", "")
                .to_optional_text()
                .filter(|secret| !secret.is_empty()),
            currency_locale: env.value("CASHIER_CURRENCY_LOCALE", "es").to_text(),
            api_base: env.value("STRIPE_API_BASE", "https://api.stripe.com").to_text(),
            webhook_secret: env.value("STRIPE_WEBHOOK_SECRET", Value::Null).to_truthy_text(),
            webhook_tolerance: match env.value("STRIPE_WEBHOOK_TOLERANCE", "300") {
                Value::Bool(_) => 0,
                tolerance => tolerance.to_int(),
            },
        }
    }

    /// The section as the request sees it: with a PHP test's overrides, when the test hooks are on.
    ///
    /// # Errors
    ///
    /// Fails when an override doesn't deserialize.
    pub async fn current() -> laravel::Result<Self> {
        let env = laravel::config().section::<Self>().clone();

        Ok(Self {
            key: parity::config("cashier.key", || env.key.clone()).await?,
            webhook_secret: parity::config("cashier.webhook.secret", || env.webhook_secret.clone())
                .await?
                .filter(|secret| !is_falsy(secret)),
            webhook_tolerance: parity::config("cashier.webhook.tolerance", || env.webhook_tolerance).await?,
            ..env
        })
    }
}
