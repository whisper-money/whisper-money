//! `App\Console\Commands\RefreshForecasts`.

use laravel::console::{Console, command};

use crate::services::forecast::refresh;

/// The forecast's background upkeep, for users with the `Forecast` flag only: freezes the forecast
/// of each month as it opens, matches recent transactions to forecast occurrences and raises
/// forecast alerts. Each user runs the hourly steps every run, and the weekly ones once a week, in
/// the run where it is Monday 06:00 on their clock.
// @parity command:forecast:refresh
#[command("forecast:refresh")]
pub async fn refresh_forecasts(console: &mut Console) -> laravel::Result<()> {
    let outcome = refresh::refresh_all(|step, user| async move { refresh::run(step, &user).await }).await?;

    console.info(format!(
        "Refreshed the forecast of {} users ({} with a failed step)",
        outcome.refreshed, outcome.failed
    ));

    Ok(())
}
