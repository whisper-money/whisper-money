//! `App\Http\Controllers\Forecast\ForecastStartOverController`: "start over" deletes what the user
//! built on the forecast in the space and takes them back to the forecast, where the review opens
//! as it does the first time.

use laravel::prelude::*;

use crate::models::User;
use crate::services::forecast::start_over;

/// `StartForecastOverRequest` takes no input, and only ever touches the signed-in user's own rows
/// in the space they are in.
// @parity form-request:App\Http\Requests\Forecast\StartForecastOverRequest
// @parity route:POST /forecast/start-over
pub async fn store(Authenticated(mut user): Authenticated<User>) -> laravel::Result<Redirect> {
    let space_id = user.active_space().await?.id;
    start_over::start_over(&user, space_id).await?;

    Ok(Redirect::to(laravel::url::to("/forecast")))
}
