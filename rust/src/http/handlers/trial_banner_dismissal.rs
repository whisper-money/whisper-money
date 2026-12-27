//! `App\Http\Controllers\TrialBannerDismissalController`: closes the trial-ending banner until its next
//! threshold, 7, 3 and 1 days before the trial ends.

use laravel::http::StatusCode;
use laravel::prelude::*;
use laravel::validation::ValidatesRequest;

use crate::models::User;
use crate::services::trial_ending_banner;

/// The `dismissalKey` of the banner the user closed, as the shared prop handed it down.
// @parity form-request:App\Http\Requests\DismissTrialBannerRequest
#[laravel::input]
pub struct ClosedBanner {
    #[validate(required, max_length(20))]
    dismissal_key: String,
}

impl ValidatesRequest for ClosedBanner {
    async fn authorize(_request: &Request) -> laravel::Result<bool> {
        Ok(true)
    }
}

// @parity route:POST /trial-banner/dismiss
pub async fn store(
    Authenticated(mut user): Authenticated<User>,
    Valid(closed): Valid<ClosedBanner>,
) -> laravel::Result<StatusCode> {
    trial_ending_banner::dismiss(&mut user, &closed.dismissal_key).await?;

    Ok(StatusCode::NO_CONTENT)
}
