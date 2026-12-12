//! `App\Services\Notifications\NotificationFeed`: the bell's rows.

use laravel::db::{self, col};

use crate::models::MonthlySummary;

/// Reads the bell's row for the report, wherever it was opened or put away
/// (`NotificationFeed::markReadForSummary`).
///
/// # Errors
///
/// Fails when the notifications can't be written.
pub async fn mark_read_for_summary(summary: &MonthlySummary) -> laravel::Result<()> {
    let summary_id = summary.id.to_string();
    let now = laravel::now().timestamp();

    db::table("notifications")
        .filter(
            col("notifiable_type").eq("App\\Models\\User")
                & col("notifiable_id").eq(summary.user_id)
                & col("read_at").is_null()
                & col("type").eq("App\\Notifications\\MonthlySummaryReady")
                & db::raw!("json_unquote(json_extract(data, '$.\"summary_id\"')) = {summary_id}"),
        )
        .update(db::Values::new().set("read_at", now).set("updated_at", now))
        .await?;

    Ok(())
}
