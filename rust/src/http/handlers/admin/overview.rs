//! `AdminController::index`: the admin's front page. The sign-up chart, the newest users, the
//! sign-up counts, the next newsletter and the integration requests most voted for.

use laravel::db::col;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::time::ToSpan;
use serde_json::{Value, json};

use super::newsletter_delivery::TIMEZONE;
use super::rows::{IntegrationRequestRow, integration_request_rows, user_row};
use crate::enums::{IntegrationRequestStatus, NewsletterStatus};
use crate::models::concerns::SoftDeletes;
use crate::models::model_date::iso8601;
use crate::models::{Newsletter, User};
use crate::services::signup_chart::signup_chart;
use crate::support::period_selection::PeriodSelection;

/// The newest sign-ups the page lists; the rest are on /admin/users.
const LATEST_USERS: u64 = 5;

/// The most voted pending integration requests the page lists; the rest are on
/// /admin/integration-requests, and the navigation's count covers them all.
const TOP_PENDING_INTEGRATION_REQUESTS: u64 = 5;

/// The days the sign-ups tile counts, compared with the same span before it.
const SIGNUP_WINDOW_DAYS: i64 = 7;

/// Every prop is lazy: moving the chart to another period reloads `signupChart` alone, and the
/// rest is then not computed at all.
// @parity route:GET /admin
// @parity inertia:admin/index
pub async fn index(Authenticated(admin): Authenticated<User>, request: Request) -> laravel::Result<Page> {
    let selection = PeriodSelection::from_request(&request);
    let locale = admin.locale.unwrap_or_default();

    Ok(inertia::render(
        "admin/index",
        props! {
            signupChart => inertia::lazy(async move || signup_chart(&selection).await),
            latestUsers => inertia::lazy(async || latest_users().await),
            userCount => inertia::lazy(async || User::query().filter(User::not_deleted()).count().await),
            recentSignups => inertia::lazy(async || recent_signups().await),
            nextNewsletter => inertia::lazy(async move || next_newsletter(&locale).await),
            integrationRequests => inertia::lazy(async || pending_integration_requests().await),
        },
    ))
}

async fn latest_users() -> laravel::Result<Vec<Value>> {
    let users = User::query()
        .filter(User::not_deleted())
        .order_by(User::created_at.desc())
        .limit(LATEST_USERS)
        .get()
        .await?;

    Ok(users.iter().map(user_row).collect())
}

/// Sign-ups in the last seven days, and in the seven before them.
async fn recent_signups() -> laravel::Result<Value> {
    let now = laravel::now().timestamp();
    let window_start = now.checked_sub((SIGNUP_WINDOW_DAYS * 24).hours())?;
    let previous_start = now.checked_sub((SIGNUP_WINDOW_DAYS * 2 * 24).hours())?;

    let current = User::query()
        .filter(User::not_deleted() & User::created_at.ge(window_start))
        .count()
        .await?;
    let previous = User::query()
        .filter(User::not_deleted() & User::created_at.ge(previous_start) & User::created_at.lt(window_start))
        .count()
        .await?;

    Ok(json!({ "current": current, "previous": previous }))
}

/// The scheduled newsletter that goes out first, in the admin's language, or null when none is
/// waiting.
async fn next_newsletter(locale: &str) -> laravel::Result<Option<Value>> {
    let newsletter = Newsletter::query()
        .filter(Newsletter::status.eq(NewsletterStatus::Scheduled) & Newsletter::scheduled_at.is_not_null())
        .order_by(Newsletter::scheduled_at.asc())
        .first()
        .await?;

    Ok(newsletter.and_then(|newsletter| {
        Some(json!({
            "id": newsletter.id,
            "subject": newsletter.subject_for(locale),
            "scheduled_at": iso8601(newsletter.scheduled_at?),
            "timezone": TIMEZONE,
        }))
    }))
}

/// The most voted integration requests waiting for review.
async fn pending_integration_requests() -> laravel::Result<Vec<IntegrationRequestRow>> {
    integration_request_rows()
        .filter(col("status").eq(IntegrationRequestStatus::Pending))
        .limit(TOP_PENDING_INTEGRATION_REQUESTS)
        .get::<IntegrationRequestRow>()
        .await
}
