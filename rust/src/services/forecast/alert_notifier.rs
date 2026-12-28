//! `App\Services\Forecast\ForecastAlertNotifier`: tells the user about strong forecast alerts they
//! have not been told about: one line in the bell and, when they want it and can receive it, one
//! email. Soft alerts are only shown in the app.
//!
//! Alerts found in the same run go out together, about the earliest month, so a run that finds
//! three tight months sends one email, not three. Each alert is claimed (`notified_at`) before
//! anything goes out, so overlapping runs send it once, and released if sending fails, or later if
//! the queued email gives up, so the next run tries again. The bell row carries the alerts it was
//! rung for, so a retry after a failed email does not ring twice.
//!
//! Neither carries an amount or an account's name: an inbox, or a bell seen over a shoulder, is not
//! the app.

use std::collections::HashMap;

use laravel::db::{self, col};
use laravel::model::update;
use laravel::notification;
use laravel::str::Uuid;
use sha1::{Digest, Sha1};

use crate::enums::ForecastAlertLevel;
use crate::jobs::SendForecastAlertEmail;
use crate::mail::ForecastAlertEmail;
use crate::models::{ForecastAlert, User};
use crate::notifications::ForecastAlertRaised;
use crate::parity::PortOf;
use crate::services::forecast::alert_service::whole_seconds_now;
use crate::services::forecast::alerts::ForecastAlertFinding;
use crate::services::forecast::calendar::{month_key, month_start};
use crate::support::dates::months_between;

/// Rings and emails for each strong alert not yet told about, claiming them first
/// (`notifyNew()`). `findings` is this run's, by key: they say why each month is short.
///
/// # Errors
///
/// Fails when the alerts can't be read or claimed, or sending fails: the claims are given back
/// first.
pub async fn notify_new(user: &User, findings: &HashMap<String, ForecastAlertFinding>) -> laravel::Result<()> {
    let mut claimed = Vec::new();
    for alert in pending(user).await? {
        if claim(alert.id).await? {
            claimed.push(alert);
        }
    }
    if claimed.is_empty() {
        return Ok(());
    }

    let ids: Vec<Uuid> = claimed.iter().map(|alert| alert.id).collect();
    let sent = send(user, &claimed, findings).await;
    if sent.is_err() {
        release(&ids).await?;
    }

    sent
}

/// Gives claims back so the next run tries again (`release()`).
///
/// # Errors
///
/// Fails when the alerts can't be written.
pub async fn release(alert_ids: &[Uuid]) -> laravel::Result<()> {
    update!(ForecastAlert::query().filter(ForecastAlert::id.is_in(alert_ids.to_vec())) {
        notified_at: None,
    })
    .await?;

    Ok(())
}

async fn pending(user: &User) -> laravel::Result<Vec<ForecastAlert>> {
    ForecastAlert::query()
        .filter(
            ForecastAlert::user_id.eq(user.id)
                & ForecastAlert::level.eq(ForecastAlertLevel::Strong)
                & ForecastAlert::resolved_at.is_null()
                & ForecastAlert::notified_at.is_null()
                & ForecastAlert::month.ge(month_start(user.local_today(), 0)),
        )
        .order_by(ForecastAlert::month)
        .get()
        .await
}

async fn send(
    user: &User,
    alerts: &[ForecastAlert],
    findings: &HashMap<String, ForecastAlertFinding>,
) -> laravel::Result<()> {
    let first = &alerts[0];
    let month = month_key(first.month);
    let signature = signature(alerts);

    if !already_rung(user, &signature).await? {
        notification::to(user)
            .send(ForecastAlertRaised {
                month: month.clone(),
                signature,
                alerts: alerts.iter().map(|alert| alert.id).collect(),
            })
            .await?;
    }

    let mut user = user.clone();
    user.load(User::setting).await?;
    if !user.can_receive_emails().await? || !user.wants_forecast_alert_email() {
        return Ok(());
    }

    SendForecastAlertEmail {
        to_email: user.email.clone(),
        to_name: user.name.clone(),
        email: ForecastAlertEmail {
            locale: user.preferred_locale().to_owned(),
            month,
            months_away: i64::from(months_between(month_start(user.local_today(), 0), first.month)),
            below_minimum: findings.get(&first.key()).is_some_and(|finding| finding.below_minimum),
            alert_ids: alerts.iter().map(|alert| alert.id).collect(),
        },
    }
    .dispatch()
    .await?;

    Ok(())
}

async fn already_rung(user: &User, signature: &str) -> laravel::Result<bool> {
    db::table("notifications")
        .filter(
            col("notifiable_type").eq("App\\Models\\User")
                & col("notifiable_id").eq(user.id)
                & col("type").eq(ForecastAlertRaised::STORED_CLASS)
                & db::raw!("json_unquote(json_extract(data, '$.\"signature\"')) = {signature}"),
        )
        .exists()
        .await
}

/// What the alerts were when they were claimed: an alert that resolves and comes back is seen
/// again, and is rung for again.
fn signature(alerts: &[ForecastAlert]) -> String {
    signature_of(alerts.iter().map(|alert| (alert.id.to_string(), alert.first_seen_at)))
}

/// [`signature`] over `(id, first seen)` pairs.
#[must_use]
pub fn signature_of(alerts: impl IntoIterator<Item = (String, laravel::time::Timestamp)>) -> String {
    let mut parts: Vec<String> = alerts
        .into_iter()
        .map(|(id, first_seen_at)| format!("{id}@{}", iso8601(first_seen_at)))
        .collect();
    parts.sort();

    hex::encode(Sha1::digest(parts.join(",").as_bytes()))
}

/// Carbon's `toIso8601String()` of a UTC instant: `2026-11-10T12:00:00+00:00`.
fn iso8601(at: laravel::time::Timestamp) -> String {
    at.strftime("%Y-%m-%dT%H:%M:%S+00:00").to_string()
}

/// Takes the alert, atomically, so overlapping runs tell about it once.
async fn claim(alert_id: Uuid) -> laravel::Result<bool> {
    let claimed =
        update!(ForecastAlert::query().filter(ForecastAlert::id.eq(alert_id) & ForecastAlert::notified_at.is_null()) {
            notified_at: Some(whole_seconds_now()),
        })
        .await?;

    Ok(claimed == 1)
}
