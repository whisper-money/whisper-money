//! Cashier's `newSubscription('default', $price)->checkout()`: the Stripe page a subscription is
//! bought on, with the parameters Cashier sends.

use laravel::model::update;

use crate::config::subscriptions::Subscriptions;
use crate::models::User;
use crate::services::stripe::{Stripe, StripeError, borrowed};
use crate::support::php_str::rawurlencode;

/// The one discount Stripe takes on a checkout, or the box to type a code in.
pub enum Discount {
    Coupon(String),
    PromotionCode(String),
    TypedByHand,
}

/// A subscription about to be bought.
pub struct Checkout {
    pub price_id: String,
    /// When the trial ends, in Unix seconds. Stripe wants it two days ahead at least, which Cashier
    /// makes sure of and every plan's trial is well past.
    pub trial_end: i64,
    /// What the subscription is tagged with in Stripe.
    pub metadata: Vec<(&'static str, String)>,
    pub discount: Discount,
}

impl Checkout {
    /// Opens the checkout for the user, whom Stripe is told about first if it doesn't know them, and
    /// returns the address of its page.
    ///
    /// # Errors
    ///
    /// Fails with a [`StripeError`] when Stripe can't be asked or refuses, and when the user or a
    /// setting can't be read or written.
    pub async fn open(&self, user: &mut User) -> laravel::Result<String> {
        let customer = customer_id(user).await?;
        let mut params = vec![
            ("mode".to_owned(), "subscription".to_owned()),
            ("customer".to_owned(), customer),
            ("line_items[0][price]".to_owned(), self.price_id.clone()),
            ("line_items[0][quantity]".to_owned(), "1".to_owned()),
            ("subscription_data[billing_mode][type]".to_owned(), "classic".to_owned()),
            ("subscription_data[trial_end]".to_owned(), self.trial_end.to_string()),
        ];
        for (index, rate) in Subscriptions::current().await?.tax_rates.into_iter().enumerate() {
            params.push((format!("subscription_data[default_tax_rates][{index}]"), rate));
        }
        let tags = [
            ("name", "default".to_owned()),
            ("type", "default".to_owned()),
            // What tells the webhooks a payment was made with the user in front of it.
            ("is_on_session_checkout", "true".to_owned()),
        ];
        for (key, value) in self.metadata.iter().cloned().chain(tags) {
            params.push((format!("subscription_data[metadata][{key}]"), value));
        }
        params.push(match &self.discount {
            Discount::Coupon(id) => ("discounts[0][coupon]".to_owned(), id.clone()),
            Discount::PromotionCode(id) => ("discounts[0][promotion_code]".to_owned(), id.clone()),
            Discount::TypedByHand => ("allow_promotion_codes".to_owned(), "true".to_owned()),
        });
        params.push(("success_url".to_owned(), laravel::url::to("/subscribe/success")));
        params.push(("cancel_url".to_owned(), laravel::url::to("/subscribe/cancel")));

        let session = Stripe::new().post("/v1/checkout/sessions", &borrowed(&params)).await?;

        session["url"]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| laravel::Error::msg("Stripe opened a checkout without an address"))
    }
}

/// `createOrGetStripeCustomer()->id`: a user Stripe already knows is asked for there.
async fn customer_id(user: &mut User) -> laravel::Result<String> {
    if let Some(id) = &user.stripe_id {
        let customer = Stripe::new().customer(id, &[]).await?;

        return id_of(&customer);
    }

    create_customer(user).await
}

/// `createAsStripeCustomer()->id`: tells Stripe about a user it doesn't know.
///
/// # Errors
///
/// Fails with a [`StripeError`] when Stripe can't be asked or refuses, and when the user can't be
/// written.
pub async fn create_customer(user: &mut User) -> laravel::Result<String> {
    let details = [("name", user.name.as_str()), ("email", user.email.as_str())];
    let known: Vec<(&str, &str)> = details
        .into_iter()
        .filter(|(_, value)| !matches!(*value, "" | "0"))
        .collect();
    let customer = Stripe::new().post("/v1/customers", &known).await?;
    let id = id_of(&customer)?;
    update!(user {
        stripe_id: Some(id.clone())
    })
    .await?;

    Ok(id)
}

/// Cashier's page to finish the payment `id`, going to `redirect` afterwards: `route('cashier.payment')`.
#[must_use]
pub fn payment_page_url(id: &str, redirect: &str) -> String {
    laravel::url::to(&format!(
        "/stripe/payment/{}?redirect={}",
        rawurlencode(id),
        rawurlencode(redirect)
    ))
}

fn id_of(customer: &serde_json::Value) -> laravel::Result<String> {
    customer["id"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| laravel::Error::msg("Stripe answered with a customer without an id"))
}

/// Whether Stripe refused because it knows no object by an id it was given.
#[must_use]
pub fn is_missing_resource(error: &laravel::Error) -> bool {
    error
        .downcast_ref::<StripeError>()
        .is_some_and(StripeError::is_missing_resource)
}
