//! How the round of bank syncs the user's visit started is going.

use laravel::prelude::*;
use laravel::task;

use crate::models::User;
use crate::services::banking::app_open_sync::{self, Status};
use crate::services::banking::psu_headers::PsuHeaders;

/// The user's round, which this request starts when it is due.
///
/// The service worker draws a cached page before the page load behind it reaches
/// [`sync_banks_on_app_open`](crate::http::middleware::sync_banks_on_app_open), so the page may ask
/// first. Whichever comes first claims the round, and the first answer the page gets is final: `none`
/// means that none is coming. So a page asks once when it loads and again only while the round isn't
/// finished: asking later on would start another in mid-visit. It ends in `/status`, which that worker never answers from its cache.
pub async fn show(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Json<Status>> {
    if let Some(round) = app_open_sync::claim(&user).await? {
        let (user, psu_headers) = (user.clone(), PsuHeaders::from_request(&request));
        task::background(async move { round.queue(&user, &psu_headers).await })?;
    }

    Ok(Json(Status::of(&user).await?))
}
