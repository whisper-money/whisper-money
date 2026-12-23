//! The way to Stripe's portal, where the user sees their invoices and changes their card.

use laravel::prelude::*;
use serde_json::Value;

use super::refused;
use crate::models::User;
use crate::services::stripe::{Stripe, StripeError};
use crate::services::stripe_customer::create_customer;

#[laravel::query]
pub struct PortalQuery {
    flow: Option<Value>,
}

/// Sends the user to the portal, or with `?flow=payment_method_update` straight to its page to
/// change the card, which the failed-payment emails and banner link to.
// @parity route:GET /settings/billing/portal
pub async fn show(
    Authenticated(mut user): Authenticated<User>,
    Query(query): Query<PortalQuery>,
) -> laravel::Result<Response> {
    if user.cannot_use_stripe().await? {
        return Ok(refused(
            "demo",
            "Billing management is not available on this account.".to_owned(),
        ));
    }

    let customer = match &user.stripe_id {
        Some(id) => id.clone(),
        None => create_customer(&mut user).await?,
    };
    let billing = laravel::url::to("/settings/billing");
    let home = [("customer", customer.as_str()), ("return_url", billing.as_str())];
    let updates_card = query.flow.as_ref().and_then(Value::as_str) == Some("payment_method_update");

    let opened = if updates_card {
        let mut params = home.to_vec();
        params.extend([
            ("flow_data[type]", "payment_method_update"),
            ("flow_data[after_completion][type]", "redirect"),
            ("flow_data[after_completion][redirect][return_url]", &billing),
        ]);
        match open(&params).await {
            // The portal is set not to change cards: its home page is still better than an error.
            Err(error) if error.is_invalid_request() => {
                laravel::report(error);
                open(&home).await
            }
            opened => opened,
        }
    } else {
        open(&home).await
    };
    let session = opened?;
    let page = session["url"]
        .as_str()
        .ok_or_else(|| laravel::Error::msg("Stripe opened the portal without an address"))?;

    Ok(Redirect::to(page).into_response())
}

async fn open(params: &[(&str, &str)]) -> Result<Value, StripeError> {
    Stripe::new().post("/v1/billing_portal/sessions", params).await
}
