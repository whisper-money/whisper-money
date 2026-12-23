//! Taking the retention discount instead of cancelling.

use laravel::prelude::*;

use super::super::to_billing;
use super::{no_longer_available, not_updated, take_step};
use crate::actions::subscriptions;
use crate::enums::CancellationOffer;
use crate::http::handlers::translate;
use crate::models::User;
use crate::services::cancellation_offers::CancellationOffers;

// @parity route:POST /settings/billing/cancellation/{cancellationSurveyResponse}/retention-coupon
pub async fn store(
    Authenticated(user): Authenticated<User>,
    Params(answer): Params<String>,
) -> laravel::Result<Response> {
    take_step(&user, &answer, async |response, subscription| {
        if CancellationOffers::new(&user, subscription)
            .retention_coupon()
            .await?
            .is_none()
        {
            return Ok(no_longer_available());
        }

        match subscriptions::apply_retention_coupon(&user, subscription).await {
            Err(error) => return not_updated(error),
            Ok(false) => return Ok(no_longer_available()),
            Ok(true) => response.mark_saved(CancellationOffer::RetentionCoupon).await?,
        }

        Ok(to_billing()
            .with(
                "success",
                translate("Done: your discount is on. Your plan carries on as usual."),
            )
            .into_response())
    })
    .await
}
