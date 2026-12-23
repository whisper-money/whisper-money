use laravel::config::Section;

use crate::parity;

/// `config/cashier.php`: the key Stripe knows us by, where its API is, and how its webhooks are
/// checked. The currency is in [`crate::config::subscriptions::Subscriptions`].
///
/// `STRIPE_API_BASE` points the Rust app at a stand-in, which PHP sets in code
/// (`Cashier::$apiBaseUrl`) instead.
#[derive(Clone, Debug, Section)]
pub struct Cashier {
    /// `cashier.key`: the one Stripe's scripts take in the browser.
    #[env("STRIPE_KEY")]
    pub key: Option<String>,
    /// `cashier.secret`.
    #[env("STRIPE_SECRET")]
    pub secret: Option<String>,
    /// `cashier.currency_locale`: how the payment page writes its amount.
    #[env("CASHIER_CURRENCY_LOCALE", default = "es".to_owned())]
    pub currency_locale: String,
    #[env("STRIPE_API_BASE", default = "https://api.stripe.com".to_owned())]
    pub api_base: String,
    /// `cashier.webhook.secret`: without one, Cashier takes any webhook unchecked.
    #[env("STRIPE_WEBHOOK_SECRET")]
    pub webhook_secret: Option<String>,
    /// `cashier.webhook.tolerance`: how many seconds a signature stays good for, or 0 for ever.
    #[env("STRIPE_WEBHOOK_TOLERANCE", default = 300)]
    pub webhook_tolerance: i64,
}

impl Cashier {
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
                .filter(|secret| !secret.is_empty()),
            webhook_tolerance: parity::config("cashier.webhook.tolerance", || env.webhook_tolerance).await?,
            ..env
        })
    }
}
