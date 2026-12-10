use laravel::config::{Env, Section};

use crate::parity;

/// The PHP app's `config/subscriptions.php` and `config/cashier.php` values the shared Inertia
/// props read, from the same variables and with the same defaults.
#[derive(Clone, Debug, Section)]
pub struct Subscriptions {
    /// `subscriptions.enabled`: off, every user has every feature without a plan.
    #[env("SUBSCRIPTIONS_ENABLED", default = false)]
    pub enabled: bool,
    /// `subscriptions.latam_pricing`: whether the regional `latam` price is offered.
    #[env("SUBSCRIPTION_LATAM_PRICING", default = false)]
    pub latam_pricing: bool,
    /// `subscriptions.default_plan`, already checked against the plans: a plan that doesn't
    /// exist falls back to `yearly`.
    #[env(with = default_plan_from_env, default = "yearly".to_owned())]
    pub default_plan: String,
    /// `subscriptions.promo.enabled`.
    #[env("PROMO_ENABLED", default = true)]
    pub promo_enabled: bool,
    /// `subscriptions.second_offer`: the paywall waits for a user's first transactions, and the
    /// second offer follows them.
    #[env("SUBSCRIPTION_SECOND_OFFER", default = false)]
    pub second_offer: bool,
    /// `subscriptions.second_offer_coupon.id`: the second offer quotes no discount without one.
    #[env("STRIPE_SECOND_OFFER_COUPON_ID", default = "wm_second_offer_30_3m")]
    pub second_offer_coupon: String,
    /// `cashier.currency`, lowercase as Cashier keeps it.
    #[env("CASHIER_CURRENCY", default = "eur")]
    pub currency: String,
}

fn default_plan_from_env(env: &Env) -> Option<String> {
    let plan = env.get::<String>("SUBSCRIPTIONS_DEFAULT_PLAN")?.trim().to_lowercase();

    Some(if crate::pricing::PLANS.contains(&plan.as_str()) {
        plan
    } else {
        "yearly".to_owned()
    })
}

impl Subscriptions {
    /// The section as the request sees it: with a PHP test's overrides, when the test hooks are on.
    ///
    /// # Errors
    ///
    /// Fails when an override doesn't deserialize.
    pub async fn current() -> laravel::Result<Self> {
        let env = laravel::config().section::<Self>().clone();

        Ok(Self {
            enabled: parity::config("subscriptions.enabled", || env.enabled).await?,
            latam_pricing: parity::config("subscriptions.latam_pricing", || env.latam_pricing).await?,
            default_plan: parity::config("subscriptions.default_plan", || env.default_plan.clone()).await?,
            promo_enabled: env.promo_enabled,
            second_offer: parity::config("subscriptions.second_offer", || env.second_offer).await?,
            second_offer_coupon: parity::config::<Option<String>>("subscriptions.second_offer_coupon.id", || {
                Some(env.second_offer_coupon.clone())
            })
            .await?
            .unwrap_or_default(),
            currency: parity::config("cashier.currency", || env.currency.clone()).await?,
        })
    }
}
