//! Moving from yearly to monthly at the next renewal instead of cancelling. Nothing changes until then:
//! the year already paid for runs out, and the renewal charges one month instead of another year.

use laravel::prelude::*;

use super::super::to_billing;
use super::{no_longer_available, not_updated, take_step};
use crate::actions::subscriptions;
use crate::enums::CancellationOffer;
use crate::http::handlers::translate;
use crate::models::{Subscription, User};
use crate::pricing::{self, MONTHLY};
use crate::services::cancellation_offers::CancellationOffers;
use crate::services::stripe_prices::price_id_or_fail;

// @parity route:POST /settings/billing/cancellation/{cancellationSurveyResponse}/switch-to-monthly
pub async fn store(
    Authenticated(user): Authenticated<User>,
    Params(answer): Params<String>,
) -> laravel::Result<Response> {
    take_step(&user, &answer, async |response, subscription| {
        let Some((tier, _)) = CancellationOffers::new(&user, subscription).monthly_switch().await? else {
            return Ok(no_longer_available());
        };

        let switches_at = match switch(subscription, tier).await {
            Err(error) => return not_updated(error),
            Ok(switches_at) => switches_at,
        };
        response.mark_saved(CancellationOffer::SwitchToMonthly).await?;

        Ok(to_billing()
            .with(
                "success",
                translate("Done: your yearly plan runs until :date, then you pay month by month.")
                    .replace(":date", &user.local_date(switches_at)),
            )
            .into_response())
    })
    .await
}

async fn switch(subscription: &mut Subscription, tier: &str) -> laravel::Result<laravel::time::Timestamp> {
    let price_id = price_id_or_fail(pricing::lookup_key(MONTHLY, tier)).await?;

    subscriptions::schedule_monthly_switch(subscription, &price_id).await
}
