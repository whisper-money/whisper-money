//! Putting the dashboard notice away (`MonthlySummaryController::dismiss`).

use laravel::prelude::*;

use super::owned_by;
use crate::models::{MonthlySummary, User};
use crate::services::notification_feed;

/// Puts the dashboard notice away. No content on purpose: a redirect would make Inertia reload
/// every deferred prop of the dashboard to hide one row.
// @parity route:POST /summaries/{summary}/dismiss
pub async fn store(
    Authenticated(user): Authenticated<User>,
    mut monthly_summary: MonthlySummary,
) -> laravel::Result<StatusCode> {
    owned_by(&monthly_summary, &user)?;
    monthly_summary.dismiss().await?;
    notification_feed::mark_read_for_summary(&monthly_summary).await?;

    Ok(StatusCode::NO_CONTENT)
}
