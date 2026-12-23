//! Moving a latam subscriber onto the standard price of the same period, the only way they get bank
//! connections. The request names no price: anyone not on latam is refused.

use laravel::prelude::*;

use super::to_billing;
use crate::actions::subscriptions;
use crate::http::handlers::translate;
use crate::models::User;
use crate::pricing;
use crate::services::stripe_checkout::payment_page_url;
use crate::services::{stripe_prices, subscribed_plan};

// @parity route:POST /settings/billing/swap-to-standard
pub async fn store(Authenticated(user): Authenticated<User>) -> laravel::Result<Response> {
    let upgrade = match user.default_subscription().await? {
        Some(subscription) => subscribed_plan::standard_upgrade(&user, &subscription)
            .await?
            .map(|plan| (subscription, plan)),
        None => None,
    };
    let Some((mut subscription, plan)) = upgrade else {
        laravel::abort!(403, "This subscription cannot be moved to the standard plan.");
    };

    let price_id = stripe_prices::price_id_or_fail(pricing::lookup_key(plan, pricing::DEFAULT_TIER)).await?;
    if let Some(payment) = subscriptions::swap_and_invoice(&mut subscription, &price_id).await? {
        // The card needs confirming (3D Secure), on Cashier's page, which comes back here.
        let page = payment_page_url(&payment, &laravel::url::to("/settings/billing"));

        return Ok(Redirect::to(page).into_response());
    }

    Ok(to_billing()
        .with(
            "success",
            translate("You are on the standard plan now. You can connect your banks."),
        )
        .into_response())
}
