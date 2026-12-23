//! `App\Http\Controllers\SecondOfferController`: the dialog a free user meets after their first
//! import, stamped as it opens so a prop resolved for a page that never painted doesn't use it up.

use laravel::http::StatusCode;
use laravel::prelude::*;

use crate::models::User;

// @parity route:POST /subscribe/second-offer/shown
pub async fn store(Authenticated(mut user): Authenticated<User>) -> laravel::Result<StatusCode> {
    user.mark_second_offer_shown().await?;

    Ok(StatusCode::NO_CONTENT)
}
