//! Two more weeks of trial instead of cancelling, once per user: the first charge moves to the new end.

use laravel::prelude::*;

use super::super::to_billing;
use super::{no_longer_available, not_updated, take_step};
use crate::actions::subscriptions;
use crate::enums::CancellationOffer;
use crate::http::handlers::translate;
use crate::models::User;
use crate::services::cancellation_offers::CancellationOffers;

// @parity route:POST /settings/billing/cancellation/{cancellationSurveyResponse}/extend-trial
pub async fn store(
    Authenticated(user): Authenticated<User>,
    Params(answer): Params<String>,
) -> laravel::Result<Response> {
    take_step(&user, &answer, async |response, subscription| {
        if CancellationOffers::new(&user, subscription)
            .trial_extension()
            .await?
            .is_none()
        {
            return Ok(no_longer_available());
        }

        let trial_ends_at = match subscriptions::extend_trial(&user, subscription, false).await {
            Err(error) => return not_updated(error),
            Ok(None) => return Ok(no_longer_available()),
            Ok(Some(trial_ends_at)) => trial_ends_at,
        };
        response.mark_saved(CancellationOffer::ExtendTrial).await?;

        Ok(to_billing()
            .with(
                "success",
                translate("Done: your trial now ends on :date.").replace(":date", &user.local_date(trial_ends_at)),
            )
            .into_response())
    })
    .await
}
