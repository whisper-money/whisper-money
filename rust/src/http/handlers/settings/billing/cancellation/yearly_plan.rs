//! Moving to the yearly plan instead of cancelling. As with the move off latam, the change is invoiced
//! right away: a paid month is credited against the year, and a trial pays nothing until it ends.

use laravel::inertia;
use laravel::prelude::*;

use super::super::to_billing;
use super::{no_longer_available, not_updated, take_step};
use crate::actions::subscriptions;
use crate::enums::CancellationOffer;
use crate::http::handlers::translate;
use crate::models::{Subscription, User};
use crate::pricing::{self, YEARLY};
use crate::services::cancellation_offers::CancellationOffers;
use crate::services::stripe_payment::billing_payment_url;
use crate::services::stripe_prices::price_id_or_fail;

// @parity route:POST /settings/billing/cancellation/{cancellationSurveyResponse}/switch-to-yearly
pub async fn store(
    Authenticated(user): Authenticated<User>,
    Params(answer): Params<String>,
) -> laravel::Result<Response> {
    take_step(&user, &answer, async |response, subscription| {
        let Some(tier) = CancellationOffers::new(&user, subscription).yearly_tier().await? else {
            return Ok(no_longer_available());
        };

        let payment = match switch(subscription, tier).await {
            Err(error) => return not_updated(error),
            Ok(payment) => payment,
        };
        response.mark_saved(CancellationOffer::SwitchToYearly).await?;

        // The invoice waits on the card (3D Secure), which Cashier's page confirms. It isn't an
        // Inertia page, so the browser leaves the app for it.
        if let Some(payment) = payment {
            return Ok(inertia::location(billing_payment_url(&payment))?.into_response());
        }

        Ok(to_billing()
            .with("success", translate("You are on the yearly plan now."))
            .into_response())
    })
    .await
}

/// `SwitchToYearly`.
async fn switch(subscription: &mut Subscription, tier: &str) -> laravel::Result<Option<String>> {
    let price_id = price_id_or_fail(pricing::lookup_key(YEARLY, tier)).await?;

    subscriptions::swap_and_invoice(subscription, &price_id).await
}
