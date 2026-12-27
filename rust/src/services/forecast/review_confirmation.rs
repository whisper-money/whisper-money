//! `App\Services\Forecast\ForecastReviewConfirmation`: what the review stores once the user
//! answers it: the yearly suggestions they add, the ones they dismiss and the payments they type in.

use std::collections::HashMap;

use laravel::cache;
use laravel::db;
use laravel::model::create;
use laravel::str::Uuid;
use laravel::time::ToSpan;
use laravel::validation::invalid;

use crate::enums::ForecastFrequency;
use crate::locale::translate;
use crate::models::{ForecastDismissal, ForecastReviewCompletion, User};
use crate::services::forecast::line_writer;
use crate::services::forecast::suggestions::{self, ForecastCandidate};
use crate::support::dates::now_seconds;

/// How long answering holds the user's lock, and how long a second answer waits for it.
const LOCK_SECONDS: i64 = 30;
const LOCK_WAIT_SECONDS: i64 = 10;

/// A payment the user typed in: a signed amount in the account's minor units, due in `month`.
#[derive(Clone, Debug)]
pub struct ManualPayment {
    pub name: String,
    pub amount: i64,
    pub month: i8,
    pub account_id: Uuid,
    pub frequency: ForecastFrequency,
}

/// The answers of the review.
#[derive(Clone, Debug, Default)]
pub struct Answers {
    /// The keys of the yearly suggestions added.
    pub annual: Vec<String>,
    /// The keys of the ones left out.
    pub dismissed: Vec<String>,
    pub manual: Vec<ManualPayment>,
}

/// Stores the answers, one user at a time, and forgets the count of suggestions waiting
/// (`confirm()`).
///
/// # Errors
///
/// Fails, as a validation error on `annual`, when a suggestion is no longer on offer, and when a row
/// can't be written or the lock isn't free in time.
pub async fn confirm(user: &User, space_id: Uuid, answers: &Answers) -> laravel::Result<()> {
    cache::lock(&format!("forecast-review:{}", user.id), LOCK_SECONDS.seconds())?
        .block(LOCK_WAIT_SECONDS.seconds())
        .get(|| apply(user, space_id, answers))
        .await?;

    suggestions::forget_count(user.id, space_id).await
}

async fn apply(user: &User, space_id: Uuid, answers: &Answers) -> laravel::Result<()> {
    let by_key: HashMap<String, ForecastCandidate> = suggestions::for_user(user.id, space_id, user.local_today())
        .await?
        .into_iter()
        .map(|candidate| (candidate.review_key(), candidate))
        .collect();
    let mut added = Vec::with_capacity(answers.annual.len());
    for key in &answers.annual {
        let Some(candidate) = by_key.get(key) else {
            invalid!(annual => translate("Some suggestions changed since you opened the review. Open it again to see them."));
        };
        added.push(candidate);
    }
    let dismissed: Vec<&ForecastCandidate> = answers
        .dismissed
        .iter()
        .filter(|key| !answers.annual.contains(key))
        .filter_map(|key| by_key.get(key))
        .collect();

    db::transaction(async |_| {
        for candidate in &added {
            line_writer::from_candidates(user, space_id, std::slice::from_ref(*candidate)).await?;
        }
        for candidate in &dismissed {
            ForecastDismissal::first_or_create(
                ForecastDismissal::user_id.eq(user.id)
                    & ForecastDismissal::space_id.eq(Some(space_id))
                    & ForecastDismissal::fingerprint.eq(candidate.identity())
                    & ForecastDismissal::kind.eq(candidate.kind),
                create!(ForecastDismissal { .. }),
            )
            .await?;
        }
        for payment in &answers.manual {
            line_writer::manual(
                user,
                space_id,
                payment.account_id,
                &payment.name,
                payment.amount,
                payment.month,
                payment.frequency,
            )
            .await?;
        }
        complete(user, space_id).await
    })
    .await
}

/// Marks the review answered in the space (`ForecastReviewCompletion`).
async fn complete(user: &User, space_id: Uuid) -> laravel::Result<()> {
    ForecastReviewCompletion::update_or_create(
        ForecastReviewCompletion::user_id.eq(user.id) & ForecastReviewCompletion::space_id.eq(Some(space_id)),
        create!(ForecastReviewCompletion {
            completed_at: now_seconds()?,
            ..
        }),
    )
    .await?;

    Ok(())
}
