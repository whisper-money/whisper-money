//! Pausing for a few months instead of cancelling: the plan stays on until the paid period ends, then
//! nothing is charged and there is no plan until the pause does.

use laravel::prelude::*;
use laravel::validation::{Rule, Rules, Valid, ValidatesRequest};

use super::super::to_billing;
use super::{no_longer_available, not_updated, take_step};
use crate::actions::subscriptions;
use crate::config::subscriptions::Subscriptions;
use crate::enums::CancellationOffer;
use crate::http::handlers::translate;
use crate::models::User;
use crate::services::cancellation_offers::{CancellationOffers, PAUSE_MONTHS};

// @parity form-request:App\Http\Requests\PauseSubscriptionRequest
#[laravel::input]
pub struct PauseLength {
    #[validate(required, invalid = "The months field must be an integer.")]
    months: i64,
}

impl ValidatesRequest for PauseLength {
    async fn authorize(_request: &Request) -> laravel::Result<bool> {
        Ok(Subscriptions::current().await?.enabled)
    }

    async fn rules(&self, _request: &Request, rules: Rules) -> laravel::Result<Rules> {
        Ok(rules.field("months", [Rule::one_of(PAUSE_MONTHS.map(|months| months.to_string()))]))
    }
}

// @parity route:POST /settings/billing/cancellation/{cancellationSurveyResponse}/pause
pub async fn store(
    Authenticated(user): Authenticated<User>,
    Params(answer): Params<String>,
    Valid(length): Valid<PauseLength>,
) -> laravel::Result<Response> {
    take_step(&user, &answer, async |response, subscription| {
        let offers = CancellationOffers::new(&user, subscription);
        let Some(starts_at) = offers.pause_starts_at().await? else {
            return Ok(no_longer_available());
        };
        let resumes_at = offers.pause_resumes_at(starts_at, length.months).await?;

        if let Err(error) = subscriptions::pause(subscription, starts_at, resumes_at).await {
            return not_updated(error);
        }
        response.mark_saved(CancellationOffer::Pause).await?;

        Ok(to_billing()
            .with(
                "success",
                translate("Done: Standard stays on until :start, then pauses until :end.")
                    .replace(":start", &user.local_date(starts_at))
                    .replace(":end", &user.local_date(resumes_at)),
            )
            .into_response())
    })
    .await
}
