//! `App\Services\Forecast\ForecastDashboardAlert`: the forecast warning the dashboard opens with:
//! the soonest month an account of the active space falls short in, from the stored alerts, so the
//! dashboard never projects the forecast. Only a strong alert that is open, not snoozed, and in a
//! month the user's plan shows counts (the month in progress and the twelve after it with Pro, the
//! next one without).
//!
//! Snoozing ("remind me in March") hides the card until the first day of the month before the
//! problem one. It covers the account's problem from that month on, so the months after it, usually
//! short for the same reason, do not take the card's place the moment it is put away.

use laravel::model::update;
use laravel::time::civil::Date;
use serde_json::{Value, json};

use crate::enums::ForecastAlertLevel;
use crate::models::concerns::{BelongsToSpace, SoftDeletes};
use crate::models::{Account, ForecastAlert, User};
use crate::services::forecast::alert_service::months_for;
use crate::services::forecast::calendar::{add_months, month_key, month_start};

/// The warning card's contents, or `None` when no strong alert is due (`for()`).
///
/// # Errors
///
/// Fails when the alerts, the accounts or the subscription can't be read.
pub async fn for_user(user: &mut User) -> laravel::Result<Option<Value>> {
    let today = user.local_today();
    let first_month = month_start(today, 0);
    let last_month = add_months(first_month, months_for(user).await? - 1);
    let space_id = user.active_space().await?.id;
    let alerts = ForecastAlert::query()
        .filter(
            ForecastAlert::user_id.eq(user.id)
                & ForecastAlert::for_space(space_id)
                & ForecastAlert::level.eq(ForecastAlertLevel::Strong)
                & ForecastAlert::resolved_at.is_null()
                & ForecastAlert::month.ge(first_month)
                & ForecastAlert::month.le(last_month)
                & (ForecastAlert::snoozed_until.is_null() | ForecastAlert::snoozed_until.le(today)),
        )
        .order_by(ForecastAlert::month)
        .order_by(ForecastAlert::first_seen_at)
        .get()
        .await?;
    let account_ids: Vec<_> = alerts.iter().map(|alert| alert.account_id).collect();
    let accounts = Account::query()
        .filter(Account::id.is_in(account_ids) & Account::not_deleted() & Account::archived_at.is_null())
        .get()
        .await?;
    let shown = alerts
        .iter()
        .find_map(|alert| Some((alert, accounts.iter().find(|account| account.id == alert.account_id)?)));

    Ok(shown.map(|(alert, account)| {
        json!({
            "id": alert.id,
            "accountId": alert.account_id,
            "accountName": account.name,
            "currencyCode": account.currency_code,
            "month": month_key(alert.month),
            "lowestBalance": alert.lowest_balance,
            "lowestOn": alert.lowest_on.map(|day| day.to_string()),
            "causes": alert.causes.clone().unwrap_or_else(|| json!([])),
            "remindOn": remind_on(alert, today).map(|day| day.to_string()),
        })
    }))
}

/// Puts the alert's account away until the first day of the month before the alert's, from the
/// alert's month on (`snooze()`). False when that day has already come: there is nothing to put
/// off.
///
/// # Errors
///
/// Fails when the alerts can't be written.
pub async fn snooze(alert: &ForecastAlert, user: &User) -> laravel::Result<bool> {
    let Some(remind_on) = remind_on(alert, user.local_today()) else {
        return Ok(false);
    };

    update!(ForecastAlert::query().filter(
        ForecastAlert::user_id.eq(user.id)
            & ForecastAlert::account_id.eq(alert.account_id)
            & ForecastAlert::resolved_at.is_null()
            & ForecastAlert::month.ge(alert.month)
            & (ForecastAlert::snoozed_until.is_null() | ForecastAlert::snoozed_until.lt(remind_on))
    ) {
        snoozed_until: Some(remind_on),
    })
    .await?;

    Ok(true)
}

/// The first day of the month before the alert's, or `None` when that day has already come.
fn remind_on(alert: &ForecastAlert, today: Date) -> Option<Date> {
    let remind_on = month_start(alert.month, -1);

    (remind_on > today).then_some(remind_on)
}
