//! How the round of bank syncs the user's visit started is going.

use laravel::prelude::*;
use laravel::task;

use crate::models::User;
use crate::services::banking::app_open_sync::{self, Status};
use crate::services::banking::psu_headers::PsuHeaders;

/// The user's round, which this request starts when it is due, and the connections it didn't ask.
///
/// The service worker draws a cached page before the page load behind it reaches
/// [`sync_banks_on_app_open`](crate::http::middleware::sync_banks_on_app_open), so the page may ask
/// first. Whichever comes first starts the round, and the first answer the page gets is final: `none`
/// means that none is coming. So a page asks once when it loads, and again only while the round is
/// running: asking later on could start another in mid-visit.
///
/// The path ends in `/status`, which the service worker never answers from its cache.
pub async fn show(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Json<Status>> {
    let connections = app_open_sync::claim(&user).await?;
    if !connections.is_empty() {
        let psu_headers = PsuHeaders::from_request(&request);
        task::background(async move {
            app_open_sync::queue(&connections, &psu_headers).await;
            Ok(())
        })?;
    }

    Ok(Json(Status::of(&user).await?))
}
