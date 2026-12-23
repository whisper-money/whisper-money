//! `App\Services\Forecast\ForecastStartOver`: deletes what the user built on the forecast in a
//! space, so its review opens again as it did the first time.

use laravel::db::{self, col};
use laravel::str::Uuid;
use serde_json::Value;

use crate::models::concerns::BelongsToSpace;
use crate::models::{
    Account, ForecastAccountSetting, ForecastAlert, ForecastDismissal, ForecastEstimateAdjustment,
    ForecastExcludedTransaction, ForecastItem, ForecastItemOverride, ForecastItemVersion, ForecastMatch,
    ForecastReviewCompletion, ForecastSnapshot, Transaction, User,
};
use crate::services::forecast::{recurring, suggestions};

/// The type of the bell rows an alert raises.
const ALERT_NOTIFICATION: &str = "App\\Notifications\\ForecastAlertRaised";

/// Deletes the user's forecast in the space: lines (the trashed too) with their amounts, overrides
/// and matches, alerts and the bell rows that name only them, the transactions left out, the
/// account settings, the adjustments, dismissals, snapshots and the review's completion
/// (`startOver()`).
///
/// # Errors
///
/// Fails when a row can't be read or deleted.
pub async fn start_over(user: &User, space_id: Uuid) -> laravel::Result<()> {
    db::transaction(async |_| {
        delete_lines(user.id, space_id).await?;
        delete_alerts(user.id, space_id).await?;
        let transactions = Transaction::query()
            .filter(Transaction::user_id.eq(user.id) & Transaction::space_id.eq(Some(space_id)))
            .select_column(Transaction::id);
        ForecastExcludedTransaction::query()
            .filter(ForecastExcludedTransaction::transaction_id.is_in(transactions))
            .delete()
            .await?;
        let accounts = Account::query()
            .filter(Account::user_id.eq(user.id) & Account::space_id.eq(Some(space_id)))
            .select_column(Account::id);
        ForecastAccountSetting::query()
            .filter(ForecastAccountSetting::account_id.is_in(accounts))
            .delete()
            .await?;
        ForecastEstimateAdjustment::query()
            .filter(ForecastEstimateAdjustment::user_id.eq(user.id) & ForecastEstimateAdjustment::for_space(space_id))
            .delete()
            .await?;
        ForecastDismissal::query()
            .filter(ForecastDismissal::user_id.eq(user.id) & ForecastDismissal::for_space(space_id))
            .delete()
            .await?;
        ForecastSnapshot::query()
            .filter(ForecastSnapshot::user_id.eq(user.id) & ForecastSnapshot::for_space(space_id))
            .delete()
            .await?;
        ForecastReviewCompletion::query()
            .filter(ForecastReviewCompletion::user_id.eq(user.id) & ForecastReviewCompletion::for_space(space_id))
            .delete()
            .await?;

        Ok(())
    })
    .await?;

    suggestions::forget_count(user.id, space_id).await?;
    recurring::forget(user.id, space_id).await
}

/// The lines of the space, the trashed too, with what hangs off them.
async fn delete_lines(user_id: Uuid, space_id: Uuid) -> laravel::Result<()> {
    let lines = || {
        ForecastItem::query()
            .filter(ForecastItem::user_id.eq(user_id) & ForecastItem::for_space(space_id))
            .select_column(ForecastItem::id)
    };
    ForecastMatch::query()
        .filter(ForecastMatch::forecast_item_id.is_in(lines()))
        .delete()
        .await?;
    ForecastItemOverride::query()
        .filter(ForecastItemOverride::forecast_item_id.is_in(lines()))
        .delete()
        .await?;
    ForecastItemVersion::query()
        .filter(ForecastItemVersion::forecast_item_id.is_in(lines()))
        .delete()
        .await?;
    ForecastItem::query()
        .filter(ForecastItem::user_id.eq(user_id) & ForecastItem::for_space(space_id))
        .delete()
        .await?;

    Ok(())
}

/// The alerts of the space, and the bell rows that don't also concern an alert of another space.
async fn delete_alerts(user_id: Uuid, space_id: Uuid) -> laravel::Result<()> {
    let other_space_alerts: Vec<String> = ForecastAlert::query()
        .filter(ForecastAlert::user_id.eq(user_id) & ForecastAlert::space_id.ne(Some(space_id)))
        .pluck(ForecastAlert::id)
        .await?
        .into_iter()
        .map(|id: Uuid| id.to_string())
        .collect();
    let bell_rows: Vec<(String, String)> = db::table("notifications")
        .filter(
            col("notifiable_type").eq("App\\Models\\User")
                & col("notifiable_id").eq(user_id)
                & col("type").eq(ALERT_NOTIFICATION),
        )
        .select((col("id"), col("data")))
        .get()
        .await?;
    let this_space_only: Vec<String> = bell_rows
        .into_iter()
        .filter(|(_, data)| !may_concern_another_space(data, &other_space_alerts))
        .map(|(id, _)| id)
        .collect();
    db::table("notifications")
        .filter(col("id").is_in(this_space_only))
        .delete()
        .await?;
    ForecastAlert::query()
        .filter(ForecastAlert::user_id.eq(user_id) & ForecastAlert::for_space(space_id))
        .delete()
        .await?;

    Ok(())
}

/// Whether a bell row may be about another space: it names one of that space's alerts, or names
/// none and the user has alerts elsewhere.
fn may_concern_another_space(data: &str, other_space_alerts: &[String]) -> bool {
    let data: Value = serde_json::from_str(data).unwrap_or(Value::Null);
    let named = data
        .get("alerts")
        .and_then(Value::as_array)
        .filter(|named| !named.is_empty());

    named.map_or(!other_space_alerts.is_empty(), |named| {
        named.iter().any(|alert| match alert {
            Value::String(alert) => other_space_alerts.contains(alert),
            other => other_space_alerts.contains(&other.to_string()),
        })
    })
}
