use laravel::config::{Env, Section};

use crate::parity;

/// The PHP app's `config/subscriptions.php` and `config/cashier.php` values the shared Inertia
/// props read, from the same variables and with the same defaults.
#[derive(Clone, Debug, Section)]
pub struct Subscriptions {
    /// `subscriptions.enabled`: off, every user has every feature without a plan.
    // @parity config:subscriptions.enabled
    #[env("SUBSCRIPTIONS_ENABLED", default = false)]
    pub enabled: bool,
    /// `subscriptions.latam_pricing`: whether the regional `latam` price is offered.
    // @parity config:subscriptions.latam_pricing
    #[env("SUBSCRIPTION_LATAM_PRICING", default = false)]
    pub latam_pricing: bool,
    /// `subscriptions.default_plan`, already checked against the plans: a plan that doesn't
    /// exist falls back to `yearly`.
    // @parity config:subscriptions.default_plan
    #[env(with = default_plan_from_env, default = "yearly".to_owned())]
    pub default_plan: String,
    /// `subscriptions.promo.enabled`.
    #[env("PROMO_ENABLED", default = true)]
    pub promo_enabled: bool,
    /// `subscriptions.second_offer`: the paywall waits for a user's first transactions, and the
    /// second offer follows them.
    // @parity config:subscriptions.second_offer
    #[env("SUBSCRIPTION_SECOND_OFFER", default = false)]
    pub second_offer: bool,
    /// `subscriptions.second_offer_coupon.id`: the second offer quotes no discount without one.
    // @parity config:subscriptions.second_offer_coupon.id
    #[env("STRIPE_SECOND_OFFER_COUPON_ID", default = "wm_second_offer_30_3m")]
    pub second_offer_coupon: String,
    /// `subscriptions.retention_coupon.id`: the cancel flow offers no discount without one.
    // @parity config:subscriptions.retention_coupon.id
    #[env("STRIPE_RETENTION_COUPON_ID", default = "wm_retention_30_3m")]
    pub retention_coupon: String,
    /// `subscriptions.free_plan_escape_delay_hours`: how long after onboarding the paywall holds back
    /// the way down to the free plan.
    // @parity config:subscriptions.free_plan_escape_delay_hours
    #[env("SUBSCRIPTIONS_FREE_PLAN_ESCAPE_DELAY_HOURS", default = 3)]
    pub free_plan_escape_delay_hours: i64,
    /// `subscriptions.tax_rates`: the Stripe tax rates every subscription starts with.
    // @parity config:subscriptions.tax_rates
    #[env(with = tax_rates_from_env, default = vec!["txr_1TPfzrLRCmKA3oWMNWmkQeq2".to_owned()])]
    pub tax_rates: Vec<String>,
    /// `subscriptions.products.pro`: the Stripe product every price belongs to.
    // @parity config:subscriptions.products.pro
    #[env("STRIPE_PRO_PRODUCT_ID", default = "prod_TYQPg0s9rpxNsU")]
    pub pro_product: String,
    /// `cashier.currency`.
    // @parity config:cashier.currency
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

/// `array_filter(explode(',', env('STRIPE_TAX_RATES')))`.
fn tax_rates_from_env(env: &Env) -> Option<Vec<String>> {
    let rates = env.get::<String>("STRIPE_TAX_RATES")?;

    Some(
        rates
            .split(',')
            .filter(|rate| !matches!(rate.trim(), "" | "0"))
            .map(str::to_owned)
            .collect(),
    )
}

/// Whether the variable is set to nothing (or `null`, `empty`…), which turns off what it names in
/// PHP. The framework's `Env` reads it as unset, and would charge the default tax rate, apply the
/// default coupon, price the default product, in the default currency, show the promotion or hold the
/// free plan back.
fn is_cleared(variable: &str) -> bool {
    std::env::var(variable).is_ok_and(|value| is_blank(&value))
}

fn is_blank(value: &str) -> bool {
    let value = ['"', '\'']
        .into_iter()
        .find_map(|quote| value.strip_prefix(quote)?.strip_suffix(quote))
        .unwrap_or(value);

    matches!(
        value.to_ascii_lowercase().as_str(),
        "" | "null" | "(null)" | "empty" | "(empty)"
    )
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
            promo_enabled: !is_cleared("PROMO_ENABLED") && env.promo_enabled,
            second_offer: parity::config("subscriptions.second_offer", || env.second_offer).await?,
            second_offer_coupon: parity::config::<Option<String>>("subscriptions.second_offer_coupon.id", || {
                (!is_cleared("STRIPE_SECOND_OFFER_COUPON_ID")).then(|| env.second_offer_coupon.clone())
            })
            .await?
            .unwrap_or_default(),
            retention_coupon: parity::config::<Option<String>>("subscriptions.retention_coupon.id", || {
                (!is_cleared("STRIPE_RETENTION_COUPON_ID")).then(|| env.retention_coupon.clone())
            })
            .await?
            .unwrap_or_default(),
            free_plan_escape_delay_hours: parity::config("subscriptions.free_plan_escape_delay_hours", || {
                if is_cleared("SUBSCRIPTIONS_FREE_PLAN_ESCAPE_DELAY_HOURS") {
                    0
                } else {
                    env.free_plan_escape_delay_hours
                }
            })
            .await?,
            tax_rates: parity::config("subscriptions.tax_rates", || {
                if is_cleared("STRIPE_TAX_RATES") {
                    Vec::new()
                } else {
                    env.tax_rates.clone()
                }
            })
            .await?,
            pro_product: if is_cleared("STRIPE_PRO_PRODUCT_ID") {
                String::new()
            } else {
                env.pro_product.clone()
            },
            currency: parity::config::<Option<String>>("cashier.currency", || {
                (!is_cleared("CASHIER_CURRENCY")).then(|| env.currency.clone())
            })
            .await?
            .unwrap_or_default(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{Subscriptions, default_plan_from_env, is_blank};
    use laravel::config::Env;

    #[test]
    fn a_variable_set_to_nothing_is_not_an_unset_one() {
        for value in ["", "\"\"", "''", "null", "(null)", "EMPTY", "(empty)"] {
            assert!(is_blank(value), "{value}");
        }
        for value in ["txr_1", "0", " "] {
            assert!(!is_blank(value), "{value}");
        }
    }

    #[test]
    fn the_switch_preselects_a_plan_that_exists() {
        for (value, expected) in [
            ("monthly", "monthly"),
            ("yearly", "yearly"),
            (" Monthly ", "monthly"),
            ("weekly", "yearly"),
            ("lifetime", "yearly"),
        ] {
            let env = Env::from_iter([("SUBSCRIPTIONS_DEFAULT_PLAN", value)]);
            assert_eq!(default_plan_from_env(&env).as_deref(), Some(expected), "{value}");
        }
        // Absent or empty: the config's own default, `yearly`.
        assert_eq!(default_plan_from_env(&Env::default()), None);
        assert_eq!(
            default_plan_from_env(&Env::from_iter([("SUBSCRIPTIONS_DEFAULT_PLAN", "")])),
            None
        );
    }

    #[test]
    fn the_latam_price_is_offered_only_with_its_switch_on() {
        for (environment, offered) in [
            (None, false),
            (Some("true"), true),
            (Some("1"), true),
            (Some("false"), false),
            (Some(""), false),
        ] {
            let env = Env::from_iter(environment.map(|value| ("SUBSCRIPTION_LATAM_PRICING", value)));
            assert_eq!(Subscriptions::from_env(&env).latam_pricing, offered, "{environment:?}");
        }
    }
}
