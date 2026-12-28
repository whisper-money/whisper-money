//! "start over" deletes what the user built on the forecast in the space and takes them back to the
//! forecast, where the review opens as it does the first time.

use laravel::prelude::*;

use crate::models::User;
use crate::services::forecast::start_over;

/// Takes no input, and only ever touches the signed-in user's own rows in the space they are in.
pub async fn store(Authenticated(mut user): Authenticated<User>) -> laravel::Result<Redirect> {
    let space_id = user.active_space().await?.id;
    start_over::start_over(&user, space_id).await?;

    Ok(Redirect::to(laravel::url::to("/forecast")))
}
