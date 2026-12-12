//! `App\Http\Controllers\ForecastAlertSnoozeController`: "remind me in March" on the dashboard's
//! forecast warning. The card goes away until the first day of the month before the problem one.
//! Behind the Forecast flag, like every forecast route.

use laravel::prelude::*;

use crate::models::{ForecastAlert, ForecastAlertPolicy, User};
use crate::services::forecast::dashboard_alert;

/// No content on purpose: a redirect would make Inertia reload every deferred prop of the
/// dashboard to hide one card. 422 when the reminder would already be due: there is nothing to
/// put off.
// @parity route:POST /forecast/alerts/{alert}/snooze
pub async fn store(Authenticated(user): Authenticated<User>, alert: ForecastAlert) -> laravel::Result<StatusCode> {
    if !user.can(ForecastAlertPolicy::update, &alert).await? {
        return Err(laravel::abort(403));
    }
    if !dashboard_alert::snooze(&alert, &user).await? {
        return Err(laravel::abort(422));
    }

    Ok(StatusCode::NO_CONTENT)
}
