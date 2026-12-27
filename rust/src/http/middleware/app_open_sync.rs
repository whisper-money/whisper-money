use laravel::http::{Method, Next, middleware};
use laravel::prelude::*;
use laravel::task;

use crate::http::current_user;
use crate::services::banking::app_open_sync;
use crate::services::banking::psu_headers::PsuHeaders;

/// Syncs the user's Enable Banking connections when they open the app, with their own request headers
/// so the bank serves it as an online fetch, outside the four unattended ones a day the scheduled sync
/// lives on: `App\Http\Middleware\SyncBanksOnAppOpen`.
///
/// Opening the app is a full page load: the Inertia visits after it carry `X-Inertia`, and a page's
/// `fetch()` calls don't ask for `text/html` by name. The page never waits for the syncs to be queued,
/// nor fails with them: it asks for the round they make up ([`app_open_sync`]) on its own.
#[middleware]
pub async fn sync_banks_on_app_open(request: Request, next: Next) -> laravel::Result<Response> {
    let visit = if is_page_load(&request) {
        current_user(&request)
            .await?
            .map(|user| (user, PsuHeaders::from_request(&request)))
    } else {
        None
    };

    let response = next.run(request).await;

    if let Some((user, psu_headers)) = visit
        && response.status().is_success()
        && let Err(error) = task::background(async move {
            match app_open_sync::claim(&user).await? {
                Some(round) => round.queue(&user, &psu_headers).await,
                None => Ok(()),
            }
        })
    {
        tracing::warn!(%error, "The banks were not synced on app open");
    }

    Ok(response)
}

fn is_page_load(request: &Request) -> bool {
    *request.method() == Method::GET
        && request.header("x-inertia").is_none()
        && request
            .header("accept")
            .is_some_and(|accept| accept.contains("text/html"))
}
