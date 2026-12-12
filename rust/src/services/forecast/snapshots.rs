//! Freezes each month's plan when the month opens, for "expected vs actual" to compare against
//! (`ForecastSnapshotService`): every occurrence of a line in the month with its planned amount,
//! and every estimated-rest row of the month. One snapshot per user, space and month, projected
//! from the first day of the month with the lines and history as they stand when it is frozen.
//!
//! Months are the owner's calendar months, so a month opens at the owner's midnight. Freezing is
//! safe to repeat: an existing snapshot is found on its (user, space, month) key and never
//! rewritten.

use laravel::db;
use laravel::model::create;
use laravel::str::Uuid;
use laravel::time::civil::Date;
use serde_json::{Value, json};

use crate::models::{ForecastSnapshot, User};
use crate::services::forecast::calendar::{month_key, month_start};
use crate::services::forecast::{enum_value, plan};

/// Freezes the owner's month in progress in each space they hold accounts in
/// (`freezeCurrentMonth()`).
///
/// # Errors
///
/// Fails when the accounts or the plan can't be read, or a snapshot can't be written.
pub async fn freeze_current_month(user: &User) -> laravel::Result<Vec<ForecastSnapshot>> {
    let month = month_start(user.local_today(), 0);
    let mut snapshots = Vec::new();
    for space_id in plan::space_ids(user.id).await? {
        snapshots.push(freeze(user, space_id, month).await?);
    }

    Ok(snapshots)
}

/// The snapshot of the month `month` falls in (`freeze()`). Looked up first rather than left to
/// the unique key: building the plan reads months of history, which a frozen month doesn't need.
///
/// # Errors
///
/// Fails when the plan can't be read or the snapshot written.
pub async fn freeze(user: &User, space_id: Uuid, month: Date) -> laravel::Result<ForecastSnapshot> {
    let month = month_start(month, 0);
    if let Some(snapshot) = existing(user.id, space_id, month).await? {
        return Ok(snapshot);
    }

    let created = create!(ForecastSnapshot {
        user_id: user.id,
        space_id: Some(space_id),
        month,
        payload: payload(user, space_id, month).await?,
        frozen_at: laravel::now().timestamp(),
    })
    .await;

    match created {
        Err(error) if db::is_unique_violation(&error) => existing(user.id, space_id, month).await?.ok_or(error),
        result => result,
    }
}

async fn existing(user_id: Uuid, space_id: Uuid, month: Date) -> laravel::Result<Option<ForecastSnapshot>> {
    ForecastSnapshot::query()
        .filter(
            ForecastSnapshot::user_id.eq(user_id)
                & ForecastSnapshot::space_id.eq(Some(space_id))
                & ForecastSnapshot::month.eq(month),
        )
        .first()
        .await
}

async fn payload(user: &User, space_id: Uuid, month: Date) -> laravel::Result<Value> {
    let plan = plan::build(user, space_id, None, 1, month).await?;
    let key = month_key(month);
    let occurrences: Vec<Value> = plan
        .input
        .occurrences
        .iter()
        .filter(|occurrence| month_key(occurrence.date) == key)
        .map(serde_json::to_value)
        .collect::<Result<_, _>>()?;
    let estimates: Vec<Value> = plan
        .category_estimates
        .iter()
        .filter(|estimate| estimate.month == key)
        .map(|estimate| {
            json!({
                "accountId": estimate.account_id,
                "categoryId": estimate.category_id,
                "kind": enum_value(&estimate.kind),
                "amount": estimate.amount,
                "basis": enum_value(&estimate.basis),
            })
        })
        .collect();

    Ok(json!({ "month": key, "occurrences": occurrences, "estimates": estimates }))
}
