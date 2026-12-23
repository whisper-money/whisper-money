use crate::config::php_env::{PhpEnv, Value, is_truthy};
use crate::parity;

/// The PHP app's `config/subscriptions.php` and `config/cashier.php` values the shared Inertia
/// props read, from the same variables, cast as those files cast them.
#[derive(Clone, Debug)]
pub struct Subscriptions {
    /// `subscriptions.enabled`, for its truth: off, every user has every feature without a plan.
    // @parity config:subscriptions.enabled
    pub enabled: bool,
    /// `subscriptions.enabled` as PHP keeps it, `env()`'s value uncast: the shared props hand it to
    /// the frontend so.
    pub enabled_as_set: serde_json::Value,
    /// `subscriptions.latam_pricing`: whether the regional `latam` price is offered.
    // @parity config:subscriptions.latam_pricing
    pub latam_pricing: bool,
    /// `subscriptions.default_plan`, already checked against the plans: a plan that doesn't
    /// exist falls back to `yearly`.
    // @parity config:subscriptions.default_plan
    pub default_plan: String,
    /// `subscriptions.promo.enabled`, uncast as the shared props hand it to the frontend.
    pub promo_enabled: serde_json::Value,
    /// `subscriptions.second_offer`: the paywall waits for a user's first transactions, and the
    /// second offer follows them.
    // @parity config:subscriptions.second_offer
    pub second_offer: bool,
    /// `subscriptions.second_offer_coupon.id`: the second offer quotes no discount without one.
    // @parity config:subscriptions.second_offer_coupon.id
    pub second_offer_coupon: String,
    /// `subscriptions.retention_coupon.id`: the cancel flow offers no discount without one.
    // @parity config:subscriptions.retention_coupon.id
    pub retention_coupon: String,
    /// `subscriptions.free_plan_escape_delay_hours`: how long after onboarding the paywall holds back
    /// the way down to the free plan.
    // @parity config:subscriptions.free_plan_escape_delay_hours
    pub free_plan_escape_delay_hours: i64,
    /// `subscriptions.tax_rates`: the Stripe tax rates every subscription starts with.
    // @parity config:subscriptions.tax_rates
    pub tax_rates: Vec<String>,
    /// `subscriptions.products.pro`: the Stripe product every price belongs to.
    // @parity config:subscriptions.products.pro
    pub pro_product: String,
    /// `config('cashier.currency', 'eur')`: a null currency reads as the default.
    // @parity config:cashier.currency
    pub currency: String,
}

impl Subscriptions {
    /// `config/subscriptions.php` and `cashier.currency`.
    #[must_use]
    pub fn from_php_env(env: &PhpEnv) -> Self {
        let enabled = env.value("SUBSCRIPTIONS_ENABLED", false).to_json();
        let plan = crate::support::php_str::trim(&env.value("SUBSCRIPTIONS_DEFAULT_PLAN", "yearly").to_text())
            .to_ascii_lowercase();

        Self {
            enabled: is_truthy(&enabled),
            enabled_as_set: enabled,
            latam_pricing: env.value("SUBSCRIPTION_LATAM_PRICING", false).to_filter_bool(),
            default_plan: if crate::pricing::PLANS.contains(&plan.as_str()) {
                plan
            } else {
                "yearly".to_owned()
            },
            promo_enabled: env.value("PROMO_ENABLED", true).to_json(),
            second_offer: env.value("SUBSCRIPTION_SECOND_OFFER", false).to_filter_bool(),
            second_offer_coupon: env
                .value("STRIPE_SECOND_OFFER_COUPON_ID", "wm_second_offer_30_3m")
                .to_text(),
            retention_coupon: env.value("STRIPE_RETENTION_COUPON_ID", "wm_retention_30_3m").to_text(),
            free_plan_escape_delay_hours: env.value("SUBSCRIPTIONS_FREE_PLAN_ESCAPE_DELAY_HOURS", "3").to_int(),
            tax_rates: env
                .value("STRIPE_TAX_RATES", "txr_1TPfzrLRCmKA3oWMNWmkQeq2")
                .to_untrimmed_list(),
            pro_product: env.value("STRIPE_PRO_PRODUCT_ID", "prod_TYQPg0s9rpxNsU").to_text(),
            currency: match env.value("CASHIER_CURRENCY", "eur") {
                Value::Null => "eur".to_owned(),
                currency => currency.to_text(),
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
        let enabled = parity::config("subscriptions.enabled", || env.enabled_as_set.clone()).await?;

        Ok(Self {
            enabled: is_truthy(&enabled),
            enabled_as_set: enabled,
            latam_pricing: parity::config("subscriptions.latam_pricing", || env.latam_pricing).await?,
            default_plan: parity::config("subscriptions.default_plan", || env.default_plan.clone()).await?,
            second_offer: parity::config("subscriptions.second_offer", || env.second_offer).await?,
            second_offer_coupon: parity::config::<Option<String>>("subscriptions.second_offer_coupon.id", || {
                Some(env.second_offer_coupon.clone())
            })
            .await?
            .unwrap_or_default(),
            retention_coupon: parity::config::<Option<String>>("subscriptions.retention_coupon.id", || {
                Some(env.retention_coupon.clone())
            })
            .await?
            .unwrap_or_default(),
            free_plan_escape_delay_hours: parity::config("subscriptions.free_plan_escape_delay_hours", || {
                env.free_plan_escape_delay_hours
            })
            .await?,
            tax_rates: parity::config("subscriptions.tax_rates", || env.tax_rates.clone()).await?,
            currency: parity::config::<Option<String>>("cashier.currency", || Some(env.currency.clone()))
                .await?
                .unwrap_or_else(|| "eur".to_owned()),
            ..env
        })
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::Subscriptions;
    use crate::config::php_env::PhpEnv;

    fn read(variables: &[(&str, &str)]) -> Subscriptions {
        let vars: HashMap<String, String> = variables
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect();

        Subscriptions::from_php_env(&PhpEnv::from_vars(vars))
    }

    #[test]
    fn the_switch_preselects_a_plan_that_exists() {
        for (value, expected) in [
            ("monthly", "monthly"),
            ("yearly", "yearly"),
            (" Monthly ", "monthly"),
            ("weekly", "yearly"),
            ("lifetime", "yearly"),
            ("", "yearly"),
        ] {
            assert_eq!(
                read(&[("SUBSCRIPTIONS_DEFAULT_PLAN", value)]).default_plan,
                expected,
                "{value}"
            );
        }
        assert_eq!(read(&[]).default_plan, "yearly");
    }

    #[test]
    fn the_latam_price_is_offered_only_with_its_switch_on() {
        for (value, offered) in [
            (None, false),
            (Some("true"), true),
            (Some("1"), true),
            (Some(" Yes "), true),
            (Some("on"), true),
            (Some("false"), false),
            (Some("abc"), false),
            (Some(""), false),
        ] {
            let variables: Vec<_> = value
                .map(|value| ("SUBSCRIPTION_LATAM_PRICING", value))
                .into_iter()
                .collect();
            assert_eq!(read(&variables).latam_pricing, offered, "{value:?}");
        }
    }

    #[test]
    fn a_variable_set_to_nothing_turns_off_what_it_names() {
        let cleared = read(&[
            ("STRIPE_TAX_RATES", ""),
            ("STRIPE_PRO_PRODUCT_ID", "null"),
            ("STRIPE_RETENTION_COUPON_ID", "(empty)"),
            ("SUBSCRIPTIONS_FREE_PLAN_ESCAPE_DELAY_HOURS", ""),
            ("CASHIER_CURRENCY", ""),
        ]);

        assert!(cleared.tax_rates.is_empty());
        assert_eq!(cleared.pro_product, "");
        assert_eq!(cleared.retention_coupon, "");
        assert_eq!(cleared.free_plan_escape_delay_hours, 0);
        assert_eq!(cleared.currency, "");
        // `config('cashier.currency', 'eur')` takes its default for a null one.
        assert_eq!(read(&[("CASHIER_CURRENCY", "null")]).currency, "eur");
    }

    #[test]
    fn the_frontend_gets_the_switches_as_set() {
        let set = read(&[("SUBSCRIPTIONS_ENABLED", "0"), ("PROMO_ENABLED", "abc")]);

        assert!(!set.enabled);
        assert_eq!(set.enabled_as_set, serde_json::json!("0"));
        assert_eq!(set.promo_enabled, serde_json::json!("abc"));
    }
}
