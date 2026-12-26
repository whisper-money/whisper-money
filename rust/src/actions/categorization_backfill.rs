//! `App\Actions\Ai\StartCategorizationBackfill`: the AI pass over everything a user left
//! uncategorized, queued when they grant AI consent.

use serde::Serialize;

use crate::jobs::ProgressStatus;
use crate::jobs::ai::{CategorizationProgress, CategorizeUncategorizedTransactionsJob};
use crate::models::concerns::SoftDeletes;
use crate::models::{Transaction, User};
use crate::services::ai::gate;

/// The backfill the client polls: its id and how many transactions it covers.
#[derive(Clone, Debug, Serialize)]
pub struct Started {
    pub job_id: String,
    pub total: usize,
}

/// Queues the backfill when the user is past onboarding, let through the gate and has something to
/// categorize, seeding the progress the client polls. `None` otherwise.
///
/// Onboarding has its own pass, on purpose later: `POST /onboarding/categorize` fires it when the
/// user leaves the AI step, after the rules that step drafted were seen. Consent is given on that
/// same step, so without the onboarding check granting it would categorize the import while the user
/// still reads "Nothing is applied that you haven't seen", and queue a second batch behind it.
///
/// # Errors
///
/// Fails when the gate or the transactions can't be read, or the job can't be queued.
pub async fn start(user: &User) -> laravel::Result<Option<Started>> {
    if !user.is_onboarded() || !gate::categorization_allows(user).await? {
        return Ok(None);
    }

    let total: usize = Transaction::query()
        .filter(
            Transaction::user_id.eq(user.id) & Transaction::not_deleted() & Transaction::pending_ai_categorization(),
        )
        .count()
        .await?
        .try_into()?;
    if total == 0 {
        return Ok(None);
    }

    let job_id = laravel::str::uuid().to_string();
    CategorizationProgress {
        status: ProgressStatus::Pending,
        total,
        ..CategorizationProgress::default()
    }
    .put(&CategorizeUncategorizedTransactionsJob::cache_key(user.id, &job_id))
    .await?;
    // A run already queued for the user leaves this one out, as PHP's unique lock does: the seeded
    // progress stays pending, and the run in flight categorizes the same rows.
    CategorizeUncategorizedTransactionsJob::dispatch_for(user.clone(), job_id.clone()).await?;

    Ok(Some(Started { job_id, total }))
}
