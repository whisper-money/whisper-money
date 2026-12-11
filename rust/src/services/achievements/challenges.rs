//! `App\Services\Achievements\Challenges`: the two medals the chrome puts in front of the reader on
//! every screen, the visit streak in the header and the pile of transactions this month left
//! without a category. Columns of the reader's own row and narrow queries only.

use std::collections::HashSet;

use laravel::time::ToSpan;
use serde_json::{Value, json};

use super::catalog::{self, Definition, VISIT_TRACKS};
use super::progress::{categorized_standing, challenge_medal};
use crate::http::middleware::current_language;
use crate::locale::Translations;
use crate::models::concerns::SoftDeletes;
use crate::models::{Achievement, Transaction, User};
use crate::services::dashboards::setup::takes_over_uncategorized_prompt;

/// The `challenges` shared prop (`Challenges::for`).
///
/// # Errors
///
/// Fails when the medals or transactions can't be read.
pub async fn for_user(user: &User) -> laravel::Result<Value> {
    // Oldest first: what is next to fall, and which visit medal landed last.
    let earned: Vec<String> = user
        .achievements()
        .order_by(Achievement::created_at)
        .order_by(Achievement::id)
        .pluck(Achievement::key)
        .await?;
    let next = catalog::next(&earned.iter().cloned().collect::<HashSet<_>>());
    let lines = Translations::of(&current_language());
    let currency = &user.currency_code;
    let medal = |definition: Option<&&Definition>, now: Option<i64>| {
        definition.map(|definition| challenge_medal(definition, currency, now, &lines))
    };

    // Both bars read the longest run, which the medal is awarded on; only the pill is live.
    let medals: Vec<Value> = [
        medal(next.get("visits"), Some(i64::from(user.longest_visit_streak))),
        medal(next.get("visit_weeks"), Some(i64::from(user.longest_visit_week_streak))),
    ]
    .into_iter()
    .flatten()
    .collect();
    let last_visit_medal = earned
        .iter()
        .rev()
        .filter_map(|key| catalog::find(key))
        .find(|definition| VISIT_TRACKS.contains(&definition.track));

    Ok(json!({
        "visit_streak": user.visit_streak,
        "medals": medals,
        "unlocked": medal(last_visit_medal.as_ref(), None),
        "uncategorized": uncategorized(user, next.get("categorized").copied(), &lines).await?,
    }))
}

/// What is left to categorize in the month in progress, or `None` when there is nothing to ask
/// for: snoozed, nothing left, or the setup card is asking for the same work.
async fn uncategorized(user: &User, next: Option<&Definition>, lines: &Translations) -> laravel::Result<Value> {
    let now = laravel::now();
    if user
        .uncategorized_prompt_snoozed_until
        .is_some_and(|until| until > now.timestamp())
    {
        return Ok(Value::Null);
    }

    let month = now.date().first_of_month();
    let count = Transaction::query()
        .filter(
            Transaction::user_id.eq(user.id)
                & Transaction::not_deleted()
                & Transaction::category_id.is_null()
                & Transaction::transaction_date.ge(month)
                & Transaction::transaction_date.lt(month.saturating_add(1.month())),
        )
        .count()
        .await?;

    if count == 0 || takes_over_uncategorized_prompt(user).await? {
        return Ok(Value::Null);
    }

    let medal = match next {
        Some(definition) => Some(challenge_medal(
            definition,
            &user.currency_code,
            Some(categorized_standing(user).await?),
            lines,
        )),
        None => None,
    };

    Ok(json!({ "count": count, "medal": medal }))
}
