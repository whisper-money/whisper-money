//! `App\Http\Controllers\UncategorizedPromptController`: "Not now" on the prompt that asks the
//! user to categorize the month. A snooze rather than a dismissal, kept on the user so it holds on
//! every device: three days, short enough that the month still gets tidied before it closes.

use laravel::model::update;
use laravel::prelude::*;
use laravel::time::{SignedDuration, Timestamp};
use serde_json::{Value, json};

use crate::models::User;

const SNOOZE_DAYS: i64 = 3;

// @parity route:POST /progress/uncategorized/snooze
pub async fn store(Authenticated(mut user): Authenticated<User>) -> laravel::Result<Json<Value>> {
    // Whole seconds, as PHP writes a timestamp column and as `toIso8601String()` reads it back.
    let now = Timestamp::from_second(laravel::now().timestamp().as_second())?;
    let snoozed_until = now + SignedDuration::from_hours(24 * SNOOZE_DAYS);

    update!(user {
        uncategorized_prompt_snoozed_until: Some(snoozed_until)
    })
    .await?;

    Ok(Json(json!({
        "snoozed_until": snoozed_until.strftime("%Y-%m-%dT%H:%M:%S+00:00").to_string(),
    })))
}
