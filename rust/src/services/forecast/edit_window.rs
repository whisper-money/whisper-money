//! `App\Services\Forecast\ForecastEditWindow`: the months of the forecast a user may change. From
//! the one in progress on; for a user without Pro, only as far as next month.

use laravel::time::civil::Date;

use crate::models::{ForecastMatch, User};
use crate::services::forecast::calendar::{month_key, month_start};
use laravel::str::Uuid;

/// Months ahead of the current one a user without Pro may plan.
const FREE_MONTHS: i32 = 1;

/// The `Y-m` of the month in progress (`firstMonth()`).
#[must_use]
pub fn first_month(user: &User) -> String {
    month_key(user.local_today())
}

/// The last month a user may change, `None` for no limit (`lastMonth()`).
///
/// # Errors
///
/// Fails when the user's plan can't be read.
pub async fn last_month(user: &User) -> laravel::Result<Option<String>> {
    if user.has_pro_plan().await? {
        return Ok(None);
    }

    Ok(Some(month_key(month_start(user.local_today(), FREE_MONTHS))))
}

/// Whether the month (`Y-m`) is one the user may change (`allowsMonth()`).
///
/// # Errors
///
/// Fails when the user's plan can't be read.
pub async fn allows_month(user: &User, month: &str) -> laravel::Result<bool> {
    let last = last_month(user).await?;

    Ok(month >= first_month(user).as_str() && last.is_none_or(|last| month <= last.as_str()))
}

/// Whether a new line may start on `date`: today or later, in a month the user may change
/// (`allowsNewDate()`).
///
/// # Errors
///
/// Fails when the user's plan can't be read.
pub async fn allows_new_date(user: &User, date: Date) -> laravel::Result<bool> {
    Ok(date >= user.local_today() && allows_month(user, &month_key(date)).await?)
}

/// Whether the occurrence of a line scheduled on `occurrence_date` may change: its month is open
/// and no transaction paid it yet (`allowsOccurrence()`).
///
/// # Errors
///
/// Fails when the plan or the matches can't be read.
pub async fn allows_occurrence(user: &User, item_id: Uuid, occurrence_date: Date) -> laravel::Result<bool> {
    if !allows_month(user, &month_key(occurrence_date)).await? {
        return Ok(false);
    }

    Ok(!ForecastMatch::query()
        .filter(ForecastMatch::forecast_item_id.eq(item_id) & ForecastMatch::occurrence_date.eq(occurrence_date))
        .exists()
        .await?)
}
