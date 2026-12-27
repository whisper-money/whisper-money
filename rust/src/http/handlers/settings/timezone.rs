//! `App\Http\Controllers\Settings\TimezoneController`: the browser fills in the timezone of a user
//! who has none yet.

use laravel::model::update;
use laravel::prelude::*;
use laravel::validation::Valid;

use crate::models::User;

// @parity form-request:App\Http\Requests\Settings\UpdateTimezoneRequest
#[laravel::input]
#[validate(anyone)]
pub struct TimezoneUpdate {
    #[validate(required, timezone)]
    timezone: String,
}

/// Never overwrites a timezone the user already has.
// @parity route:PATCH /settings/timezone
pub async fn update(
    Authenticated(mut user): Authenticated<User>,
    Valid(form): Valid<TimezoneUpdate>,
) -> laravel::Result<StatusCode> {
    if user.timezone.is_none() {
        update!(user {
            timezone: form.timezone
        })
        .await?;
    }

    Ok(StatusCode::NO_CONTENT)
}
