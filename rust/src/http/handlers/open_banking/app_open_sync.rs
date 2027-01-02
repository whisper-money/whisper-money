//! How the round of bank syncs the user's visit started is going.

use laravel::prelude::*;
use laravel::task;
use laravel::time::Timestamp;

use crate::models::User;
use crate::services::banking::app_open_sync::{self, Status};
use crate::services::banking::psu_headers::PsuHeaders;

#[laravel::query]
pub struct StatusQuery {
    /// The `result_at` of the last answer whose result the user saw, as this device remembers it. Text,
    /// so that one that isn't a time counts as none.
    seen_until: Option<String>,
}

/// The user's round, which this request starts when it is due, and the connections it didn't ask.
///
/// The service worker draws a cached page before the page load behind it reaches
/// [`sync_banks_on_app_open`](crate::http::middleware::sync_banks_on_app_open), so the page may ask
/// first. Whichever comes first starts the round, and the first answer the page gets is final: `none`
/// means that none is coming. So a page asks when it loads and when the user comes back to it after a
/// while, which counts as opening the app, and otherwise only while the round is running: asking at any
/// other time could start another in mid-visit.
///
/// The path ends in `/status`, which the service worker never answers from its cache.
pub async fn show(
    Authenticated(user): Authenticated<User>,
    Query(query): Query<StatusQuery>,
    request: Request,
) -> laravel::Result<Json<Status>> {
    let connections = app_open_sync::claim(&user).await?;
    if !connections.is_empty() {
        let psu_headers = PsuHeaders::from_request(&request);
        task::background(async move {
            app_open_sync::queue(&connections, &psu_headers).await;
            Ok(())
        })?;
    }

    let seen_until = query.seen_until.and_then(|time| time.parse::<Timestamp>().ok());

    Ok(Json(Status::of(&user, seen_until).await?))
}
