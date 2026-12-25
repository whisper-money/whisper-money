use laravel::cache;
use laravel::http::{Method, Next, middleware};
use laravel::prelude::*;
use laravel::task;
use laravel::time::ToSpan;

use crate::config::accounts::Accounts;
use crate::config::services::Services;
use crate::enums::BankingProvider;
use crate::http::current_user;
use crate::jobs::banking::SyncBankingConnectionJob;
use crate::models::concerns::SoftDeletes;
use crate::models::{BankingConnection, User};
use crate::services::banking::psu_headers::PsuHeaders;

/// At most one round of online syncs per user in this window, however many tabs they open.
const USER_COOLDOWN_MINUTES: i64 = 30;

/// A connection synced more recently than this has nothing new enough to ask the bank for.
const RECENTLY_SYNCED_MINUTES: i64 = 15;

/// Syncs the user's Enable Banking connections when they open the app, with their own request headers
/// so the bank serves it as an online fetch, outside the four unattended ones a day the scheduled sync
/// lives on: `App\Http\Middleware\SyncBanksOnAppOpen`.
///
/// Opening the app is a full page load: the Inertia visits after it carry `X-Inertia`, and a page's
/// `fetch()` calls don't ask for `text/html` by name. The page never waits for the syncs to be queued,
/// nor fails with them.
#[middleware]
pub async fn sync_banks_on_app_open(request: Request, next: Next) -> laravel::Result<Response> {
    let visit = if is_page_load(&request) && Services::current().await?.open_banking_enabled {
        current_user(&request)
            .await?
            .map(|user| (user, PsuHeaders::from_request(&request)))
    } else {
        None
    };

    let response = next.run(request).await;

    if let Some((user, psu_headers)) = visit
        && response.status().is_success()
        && let Err(error) = task::background(async move { sync_banks_of(&user, &psu_headers).await })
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

async fn sync_banks_of(user: &User, psu_headers: &PsuHeaders) -> laravel::Result<()> {
    if user.is_restricted_shared_account(&Accounts::current().await?) {
        return Ok(());
    }
    let cooldown = format!("banking:app-open-sync:{}", user.id);
    if !cache::add(&cooldown, true, USER_COOLDOWN_MINUTES.minutes()).await? {
        return Ok(());
    }

    let recently = laravel::now().timestamp() - RECENTLY_SYNCED_MINUTES.minutes();
    let connections = BankingConnection::query()
        .filter(
            BankingConnection::user_id.eq(user.id)
                & BankingConnection::not_deleted()
                & BankingConnection::provider.eq(BankingProvider::EnableBanking)
                & BankingConnection::syncable_state()
                & BankingConnection::not_synced_since(recently),
        )
        .get()
        .await?;
    for connection in &connections {
        if !connection.is_off_owners_plan(user).await? {
            SyncBankingConnectionJob::queue_online(connection, psu_headers.clone()).await?;
        }
    }

    Ok(())
}
