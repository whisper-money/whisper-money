//! `App\Services\Achievements\Awarder`: records the medals a sweep found, and says so.
//!
//! A reader's first sweep reads their whole history and can unlock twenty medals at once: those
//! are recorded silently and one welcome row says how many. Every later medal gets its own row in
//! the bell, and the batch one email.

use std::collections::HashSet;
use std::str::FromStr;

use laravel::db;
use laravel::model::{create, update};
use laravel::notification;
use laravel::numeric::Decimal;
use laravel::time::civil::Date;

use super::evaluator::{self, Unlock, Unlocks};
use crate::jobs::drip::SendAchievementsEmailJob;
use crate::models::{Achievement, User};
use crate::notifications::{AchievementUnlocked, AchievementsWelcome};

/// Evaluates the user's history and records what is new, announcing it unless `notify` is off
/// (`sweep()`). Returns the medals recorded.
///
/// # Errors
///
/// Fails when the history can't be read or converted, or the medals can't be written.
pub async fn sweep(user: &mut User, notify: bool) -> laravel::Result<Vec<Achievement>> {
    let backfill = !user.achievements().exists().await?;
    let found = evaluator::evaluate(user).await?;
    let recorded = record(user, found).await?;

    // Rewritten on every pass: the account menu reads it, and a row deleted by hand must not leave
    // the badge wrong forever.
    tally(user).await?;

    if recorded.is_empty() || !notify {
        return Ok(recorded);
    }

    if backfill {
        notification::to(&*user)
            .send(AchievementsWelcome { count: recorded.len() })
            .await?;

        return Ok(recorded);
    }

    announce(user, recorded).await
}

/// The visit medals a run has just earned, recorded on the request that moved it
/// (`awardVisitRuns()`). Skipped for a reader the sweep has never been through, whose first pass
/// says it all with a single welcome row.
///
/// # Errors
///
/// Fails when the medals can't be read or written.
pub async fn award_visit_runs(user: &mut User) -> laravel::Result<Vec<Achievement>> {
    if !user.achievements().exists().await? {
        return Ok(Vec::new());
    }

    let recorded = record(user, evaluator::visit_runs(user)).await?;
    if recorded.is_empty() {
        return Ok(recorded);
    }

    tally(user).await?;

    announce(user, recorded).await
}

/// One row in the bell per medal, and one email for the batch.
async fn announce(user: &User, recorded: Vec<Achievement>) -> laravel::Result<Vec<Achievement>> {
    for achievement in &recorded {
        notification::to(user)
            .send(AchievementUnlocked {
                achievement: achievement.clone(),
            })
            .await?;
    }

    // The preference is read off the settings row, which the sweep doesn't load; an unloaded row
    // reads as "wants it". The job checks it again when it runs.
    let mut with_setting = user.clone();
    with_setting.load(User::setting).await?;
    if with_setting.wants_achievements_email() {
        SendAchievementsEmailJob {
            user: user.clone(),
            achievement_ids: recorded.iter().map(|achievement| achievement.id).collect(),
        }
        .dispatch()
        .await?;
    }

    Ok(recorded)
}

async fn tally(user: &mut User) -> laravel::Result<()> {
    let count = u16::try_from(user.achievements().count().await?).unwrap_or(u16::MAX);

    update!(user {
        achievements_count: count
    })
    .await
}

/// Writes the medals not recorded yet, oldest first, so a backfill reads as a life in order. A
/// second request can write the same medal in between: the unique index settles who wins, and only
/// the request that wrote the row gets it back to announce.
async fn record(user: &mut User, found: Unlocks) -> laravel::Result<Vec<Achievement>> {
    let known: HashSet<String> = user.achievements().pluck(Achievement::key).await?.into_iter().collect();
    let mut found: Unlocks = found.into_iter().filter(|(key, _)| !known.contains(key)).collect();
    if found.is_empty() {
        return Ok(Vec::new());
    }

    found.sort_by(|(_, first), (_, second)| first.month.cmp(&second.month));
    let space_id = user.active_space().await?.id;
    let mut recorded = Vec::new();

    for (key, unlock) in found {
        let created = create!(Achievement {
            user_id: user.id,
            space_id: Some(space_id),
            key: key,
            achieved_on: Date::from_str(&unlock.achieved_on())?,
            value: unlock.value,
            percent: percent_of(&unlock)?,
            currency_code: unlock.currency.clone(),
        })
        .await;

        match created {
            Ok(achievement) => recorded.push(achievement),
            Err(error) if db::is_unique_violation(&error) => {}
            Err(error) => return Err(error),
        }
    }

    Ok(recorded)
}

/// The rate as the `decimal(8, 2)` column takes PHP's float: written out as PHP writes it.
fn percent_of(unlock: &Unlock) -> laravel::Result<Option<Decimal>> {
    unlock
        .percent
        .map(|percent| Decimal::from_str(&percent.to_string()).map_err(|error| laravel::Error::msg(error.to_string())))
        .transpose()
}
