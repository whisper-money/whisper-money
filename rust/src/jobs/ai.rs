//! The AI categorization jobs (`App\Jobs\Categorize*TransactionsJob`).

use std::time::Duration;

use laravel::cache;
use laravel::queue::{IntoMiddleware, JobId, Queueable, job};
use laravel::str::Uuid;
use laravel::time::ToSpan;
use serde::{Deserialize, Serialize};

use super::ProgressStatus;
use crate::config::ai::AiCategorization;
use crate::models::User;
use crate::parity::PortOf;
use crate::queue::middleware::{ReleaseUniqueLock, dispatch_unique_pending, release_unique_lock};
use crate::services::ai::gate;

/// The unique lock outlives a worker that died mid-run, comfortably longer than a full run.
const UNIQUE_FOR: Duration = Duration::from_secs(1800);

/// Where a categorization backfill stands, as the transactions page polls it.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct CategorizationProgress {
    pub status: ProgressStatus,
    pub processed: usize,
    pub total: usize,
    pub applied: usize,
}

impl CategorizationProgress {
    /// Stores the progress under `key` for an hour.
    ///
    /// # Errors
    ///
    /// Fails when the cache can't be written.
    pub async fn put(&self, key: &str) -> laravel::Result<()> {
        cache::put(key, self, 1.hours()).await
    }

    /// The progress under `key`, `None` when there is none or it can't be read (such as one PHP
    /// wrote).
    pub async fn get(key: &str) -> Option<Self> {
        cache::get(key).await.ok().flatten()
    }
}

/// Categorizes everything a user left uncategorized once they grant AI consent outside the
/// onboarding, writing its progress for the transactions page to poll. One run per user at a time
/// (`ShouldBeUnique`): a second "Enable AI" click would bill the model again for the same rows. One
/// attempt: a rerun would reset the progress and bill again.
///
/// Partial: the categorization itself (`AiCategorizer::backfill()`) comes with D5b. A user the gate
/// turns away gets PHP's "done, nothing processed"; for anyone else the run fails, and the client
/// stops polling on a failed status.
// @parity job:App\Jobs\CategorizeUncategorizedTransactionsJob partial
#[derive(Queueable, Serialize)]
pub struct CategorizeUncategorizedTransactionsJob {
    pub user: User,
    #[serde(rename = "jobId")]
    pub job_id: String,
}

#[job(queue = "ai", tries = 1, timeout = 300.seconds())]
impl CategorizeUncategorizedTransactionsJob {
    fn middleware(&self) -> impl IntoMiddleware {
        ReleaseUniqueLock::new::<Self>(self.user.id)
    }

    async fn handle(self) -> laravel::Result<()> {
        if !gate::categorization_allows(&self.user).await? {
            return self
                .progress(ProgressStatus::Done, CategorizationProgress::default())
                .await;
        }

        Err(laravel::Error::msg(
            "AI categorization isn't ported to Rust yet (D5b): the backfill can't run.",
        ))
    }

    async fn failed(self, _error: &laravel::Error) -> laravel::Result<()> {
        let reached = CategorizationProgress::get(&Self::cache_key(self.user.id, &self.job_id))
            .await
            .unwrap_or_default();
        let marked = self.progress(ProgressStatus::Failed, reached).await;
        release_unique_lock::<Self>(self.user.id).await?;

        marked
    }
}

impl CategorizeUncategorizedTransactionsJob {
    /// `categorize_transactions_job_{user}_{job}`: where a backfill reports its progress.
    #[must_use]
    pub fn cache_key(user_id: Uuid, job_id: &str) -> String {
        format!("categorize_transactions_job_{user_id}_{job_id}")
    }

    /// Queues the job on `ai_categorization.queue` (`viaQueue()`; the `ai` of `#[job]` is its default), unless a run for the same user is
    /// still queued or running.
    ///
    /// # Errors
    ///
    /// Fails when the lock can't be read or the job can't be queued.
    pub async fn dispatch_for(user: User, job_id: String) -> laravel::Result<Option<JobId>> {
        let queue = AiCategorization::queue().await?;
        let unique_id = user.id;

        dispatch_unique_pending(Self { user, job_id }.dispatch().on_queue(queue), unique_id, UNIQUE_FOR).await
    }

    async fn progress(&self, status: ProgressStatus, counts: CategorizationProgress) -> laravel::Result<()> {
        CategorizationProgress { status, ..counts }
            .put(&Self::cache_key(self.user.id, &self.job_id))
            .await
    }
}

impl PortOf for CategorizeUncategorizedTransactionsJob {
    const PHP_CLASS: &'static str = "App\\Jobs\\CategorizeUncategorizedTransactionsJob";
}
