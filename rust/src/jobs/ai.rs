//! The AI categorization jobs (`App\Jobs\Categorize*TransactionsJob`,
//! `RetryTransientAiCategorizationJob`) and the queued half of the listener that categorizes a new
//! transaction.

use std::time::Duration;

use laravel::cache;
use laravel::queue::{IntoMiddleware, JobId, Queueable, job};
use laravel::str::Uuid;
use laravel::time::ToSpan;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::ProgressStatus;
use crate::config::ai::AiCategorization;
use crate::enums::ImportAiStatus;
use crate::models::concerns::SoftDeletes;
use crate::models::{Import, SuggestionRun, Transaction, User};
use crate::parity::PortOf;
use crate::queue::middleware::{ReleaseUniqueLock, dispatch_unique_pending, release_unique_lock};
use crate::services::ai::categorization::{self, BackfillProgress, ProgressSink};
use crate::services::ai::{gate, recurring_kinds, rule_suggestions};
use crate::services::error_tracking;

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
// @parity job:App\Jobs\CategorizeUncategorizedTransactionsJob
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

        let mut sink = CacheProgress(&self);
        let reached = categorization::backfill(&self.user, &mut sink, None).await?;

        self.progress(ProgressStatus::Done, reached.into()).await
    }

    async fn failed(self, _error: &laravel::Error) -> laravel::Result<()> {
        let marked = Self::mark_failed(self.user.id, &self.job_id).await;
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

    /// `failed()`'s progress: marked failed, with the counts the run had reached.
    ///
    /// # Errors
    ///
    /// Fails when the cache can't be written.
    pub async fn mark_failed(user_id: Uuid, job_id: &str) -> laravel::Result<()> {
        let key = Self::cache_key(user_id, job_id);
        let reached = CategorizationProgress::get(&key).await.unwrap_or_default();

        CategorizationProgress {
            status: ProgressStatus::Failed,
            ..reached
        }
        .put(&key)
        .await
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

/// A backfill's progress, written where the job's client polls it.
struct CacheProgress<'a>(&'a CategorizeUncategorizedTransactionsJob);

impl ProgressSink for CacheProgress<'_> {
    async fn report(&mut self, progress: BackfillProgress) -> laravel::Result<()> {
        self.0.progress(ProgressStatus::Processing, progress.into()).await
    }
}

impl From<BackfillProgress> for CategorizationProgress {
    fn from(progress: BackfillProgress) -> Self {
        Self {
            status: ProgressStatus::Pending,
            processed: progress.processed,
            total: progress.total,
            applied: progress.applied,
        }
    }
}

impl PortOf for CategorizeUncategorizedTransactionsJob {
    const STORED_CLASS: &'static str = "App\\Jobs\\CategorizeUncategorizedTransactionsJob";
}

/// Categorizes what a full import left uncategorized, in one batch once every category from the
/// file exists, recording the progress on the import's stats. One run per import at a time, one
/// attempt.
// @parity job:App\Jobs\CategorizeImportedTransactionsJob
#[derive(Queueable, Serialize)]
pub struct CategorizeImportedTransactionsJob {
    pub import: Import,
}

#[job(queue = "ai", tries = 1, timeout = 600.seconds())]
impl CategorizeImportedTransactionsJob {
    fn middleware(&self) -> impl IntoMiddleware {
        ReleaseUniqueLock::new::<Self>(self.import.id)
    }

    async fn handle(self) -> laravel::Result<()> {
        error_tracking::set_tag("full_import_id", self.import.id);
        let Some(mut import) = self.import.fresh().await? else {
            return Ok(());
        };
        // Checked again at run time: the plan or the consent may have lapsed while the job waited,
        // or the import been undone.
        let user = User::find(import.user_id).await?;
        let allowed = match &user {
            Some(user) if import.undone_at.is_none() => gate::categorization_allows(user).await?,
            _ => false,
        };
        let Some(user) = user.filter(|_| allowed) else {
            return import
                .record_stats(json!({ "ai": { "status": ImportAiStatus::Unavailable } }))
                .await;
        };

        let import_id = import.id;
        let reached = categorization::backfill(&user, &mut ImportProgress(&mut import), Some(import_id)).await?;
        let uncategorized = Transaction::query()
            .filter(
                Transaction::import_id.eq(import.id) & Transaction::category_id.is_null() & Transaction::not_deleted(),
            )
            .count()
            .await?;

        import
            .record_stats(json!({
                "ai": {
                    "status": ImportAiStatus::Done,
                    "processed": reached.processed,
                    "total": reached.total,
                    "applied": reached.applied,
                },
                "uncategorized": uncategorized,
            }))
            .await
    }

    async fn failed(self, _error: &laravel::Error) -> laravel::Result<()> {
        if let Some(mut import) = self.import.fresh().await? {
            import
                .record_stats(json!({ "ai": { "status": ImportAiStatus::Failed } }))
                .await?;
        }

        release_unique_lock::<Self>(self.import.id).await
    }
}

impl CategorizeImportedTransactionsJob {
    /// Queues the job on `ai_categorization.queue`, unless a run for the same import is still
    /// queued or running.
    ///
    /// # Errors
    ///
    /// Fails when the lock can't be read or the job can't be queued.
    pub async fn dispatch_for(import: Import) -> laravel::Result<Option<JobId>> {
        let queue = AiCategorization::queue().await?;
        let unique_id = import.id;

        dispatch_unique_pending(Self { import }.dispatch().on_queue(queue), unique_id, UNIQUE_FOR).await
    }
}

/// Has the AI tell subscriptions from fixed costs among the recurring charges of a space nobody
/// classified yet. Queued when the transactions page sends its "Recurring charges" panel with such a
/// charge in it; the next visit shows the result. One run per user and space at a time
/// (`ShouldBeUnique`), and one attempt: a retry would bill Jev again for the charges it answered.
// @parity job:App\Jobs\ClassifyRecurringChargesJob
#[derive(Queueable, Serialize)]
pub struct ClassifyRecurringChargesJob {
    pub user: User,
    #[serde(rename = "spaceId")]
    pub space_id: Uuid,
}

#[job(queue = "ai", tries = 1, timeout = 120.seconds())]
impl ClassifyRecurringChargesJob {
    fn middleware(&self) -> impl IntoMiddleware {
        ReleaseUniqueLock::new::<Self>(self.unique_id())
    }

    /// Checked again at run time: the plan or the AI consent may have lapsed while the job waited.
    async fn handle(self) -> laravel::Result<()> {
        if gate::categorization_allows(&self.user).await? {
            recurring_kinds::classify(&self.user, self.space_id).await?;
        }

        Ok(())
    }

    async fn failed(self, _error: &laravel::Error) -> laravel::Result<()> {
        release_unique_lock::<Self>(self.unique_id()).await
    }
}

impl ClassifyRecurringChargesJob {
    /// The unique lock outlives a worker that died mid-run (`uniqueFor`).
    const UNIQUE_FOR: Duration = Duration::from_secs(600);

    fn unique_id(&self) -> String {
        format!("{}:{}", self.user.id, self.space_id)
    }

    /// Queues the job on `ai_categorization.queue` (`viaQueue()`), unless a run for the same user
    /// and space is still queued or running.
    ///
    /// # Errors
    ///
    /// Fails when the lock can't be read or the job can't be queued.
    pub async fn dispatch_for(user: User, space_id: Uuid) -> laravel::Result<Option<JobId>> {
        let queue = AiCategorization::queue().await?;
        let job = Self { user, space_id };
        let unique_id = job.unique_id();

        dispatch_unique_pending(job.dispatch().on_queue(queue), unique_id, Self::UNIQUE_FOR).await
    }
}

impl PortOf for ClassifyRecurringChargesJob {
    const STORED_CLASS: &'static str = "App\\Jobs\\ClassifyRecurringChargesJob";
}

/// An import's AI progress, on its stats.
struct ImportProgress<'a>(&'a mut Import);

impl ProgressSink for ImportProgress<'_> {
    async fn report(&mut self, progress: BackfillProgress) -> laravel::Result<()> {
        self.0
            .record_stats(json!({
                "ai": {
                    "status": ImportAiStatus::Running,
                    "processed": progress.processed,
                    "total": progress.total,
                    "applied": progress.applied,
                },
            }))
            .await
    }
}

impl PortOf for CategorizeImportedTransactionsJob {
    const STORED_CLASS: &'static str = "App\\Jobs\\CategorizeImportedTransactionsJob";
}

/// Categorizes, in one batch, whatever the rules drafted during onboarding left uncategorized, when
/// the user leaves that step: one model request for the import rather than one per transaction.
// @parity job:App\Jobs\CategorizeOnboardingTransactionsJob
#[derive(Queueable, Serialize)]
pub struct CategorizeOnboardingTransactionsJob {
    pub user: User,
}

// The `ai` worker's `--tries=3`, which PHP's job leaves the count to.
#[job(queue = "ai", tries = 3, timeout = 300.seconds())]
impl CategorizeOnboardingTransactionsJob {
    async fn handle(self) -> laravel::Result<()> {
        backfill_if_allowed(&self.user).await
    }
}

impl CategorizeOnboardingTransactionsJob {
    /// Queues the job on `ai_categorization.queue`.
    ///
    /// # Errors
    ///
    /// Fails when the job can't be queued.
    pub async fn dispatch_for(user: User) -> laravel::Result<Option<JobId>> {
        let queue = AiCategorization::queue().await?;

        Self { user }.dispatch().on_queue(queue).await
    }
}

impl PortOf for CategorizeOnboardingTransactionsJob {
    const STORED_CLASS: &'static str = "App\\Jobs\\CategorizeOnboardingTransactionsJob";
}

/// Categorizes a user's pending transactions again, `ai_categorization.retry_delay` minutes after
/// the provider turned a chunk away as down or busy. One run per user at a time, one attempt.
// @parity job:App\Jobs\RetryTransientAiCategorizationJob
#[derive(Queueable, Serialize)]
pub struct RetryTransientAiCategorizationJob {
    pub user: User,
}

#[job(queue = "ai", tries = 1, timeout = 300.seconds())]
impl RetryTransientAiCategorizationJob {
    fn middleware(&self) -> impl IntoMiddleware {
        ReleaseUniqueLock::new::<Self>(self.user.id)
    }

    async fn handle(self) -> laravel::Result<()> {
        backfill_if_allowed(&self.user).await
    }

    async fn failed(self, _error: &laravel::Error) -> laravel::Result<()> {
        release_unique_lock::<Self>(self.user.id).await
    }
}

impl RetryTransientAiCategorizationJob {
    /// Queues the retry on `ai_categorization.queue`, delayed by `ai_categorization.retry_delay`
    /// minutes, unless one for the same user is still queued or running.
    ///
    /// # Errors
    ///
    /// Fails when the lock can't be read or the job can't be queued.
    pub async fn dispatch_for(user: User) -> laravel::Result<Option<JobId>> {
        let queue = AiCategorization::queue().await?;
        let delay = laravel::config().section::<AiCategorization>().retry_delay;
        let unique_id = user.id;

        dispatch_unique_pending(
            Self { user }.dispatch().on_queue(queue).delay(delay.minutes()),
            unique_id,
            UNIQUE_FOR,
        )
        .await
    }
}

impl PortOf for RetryTransientAiCategorizationJob {
    const STORED_CLASS: &'static str = "App\\Jobs\\RetryTransientAiCategorizationJob";
}

/// The queued half of `App\Listeners\CategorizeTransactionWithAi`: categorizes one transaction
/// created outside an import. Queued by [`crate::listeners::categorize_transaction_with_ai`] and
/// recorded by the queue fakes as PHP's `CallQueuedListener`, so it has no `PortOf` of its own: its
/// parity marker is the listener's.
#[derive(Queueable, Serialize)]
pub struct CategorizeTransactionWithAi {
    pub transaction_id: Uuid,
}

// The `ai` worker's `--tries=3`, which PHP's listener leaves the count to.
#[job(queue = "ai", tries = 3)]
impl CategorizeTransactionWithAi {
    async fn handle(self) -> laravel::Result<()> {
        // Checked again at run time: eligibility or the category may have changed while it waited.
        let Some(transaction) = Transaction::find(self.transaction_id).await? else {
            return Ok(());
        };
        if let Some(user) = should_categorize(&transaction).await? {
            categorization::run(&user, vec![transaction]).await?;
        }

        Ok(())
    }
}

impl CategorizeTransactionWithAi {
    /// Queues the job on `ai_categorization.queue`.
    ///
    /// # Errors
    ///
    /// Fails when the job can't be queued.
    pub async fn dispatch_for(transaction_id: Uuid) -> laravel::Result<Option<JobId>> {
        let queue = AiCategorization::queue().await?;

        Self { transaction_id }.dispatch().on_queue(queue).await
    }
}

/// Categorizes everything the user left uncategorized, when the gate still lets them through: it is
/// checked at run time, as the plan or the consent may have lapsed while the job waited.
async fn backfill_if_allowed(user: &User) -> laravel::Result<()> {
    if gate::categorization_allows(user).await? {
        categorization::backfill(user, &mut (), None).await?;
    }

    Ok(())
}

/// `CategorizeTransactionWithAi::shouldCategorize()`: the transaction's owner, when it is
/// uncategorized, not an import's (which is categorized in one batch once every category from the
/// file exists), and its owner is onboarded (the onboarding categorizes its import in one batch
/// when the user leaves the AI step) and let through the gate.
///
/// # Errors
///
/// Fails when the owner or the gate can't be read.
pub async fn should_categorize(transaction: &Transaction) -> laravel::Result<Option<User>> {
    if transaction.category_id.is_some() || transaction.import_id.is_some() {
        return Ok(None);
    }
    let Some(user) = User::find(transaction.user_id).await? else {
        return Ok(None);
    };
    if !user.is_onboarded() || !gate::categorization_allows(&user).await? {
        return Ok(None);
    }

    Ok(Some(user))
}

/// Drafts the rule suggestions of a pending run, which can wait on a slow model.
// @parity job:App\Jobs\GenerateRuleSuggestionsJob
#[derive(Queueable, Serialize)]
pub struct GenerateRuleSuggestionsJob {
    pub run: SuggestionRun,
}

// The `default` worker's `--tries=3`, which PHP's job leaves the count to.
#[job(tries = 3, timeout = 120.seconds(), fail_when_missing_models)]
impl GenerateRuleSuggestionsJob {
    async fn handle(self) -> laravel::Result<()> {
        rule_suggestions::run(self.run).await?;

        Ok(())
    }

    async fn failed(self, error: &laravel::Error) -> laravel::Result<()> {
        rule_suggestions::fail_unfinished(&self.run, error).await
    }
}

impl PortOf for GenerateRuleSuggestionsJob {
    const STORED_CLASS: &'static str = "App\\Jobs\\GenerateRuleSuggestionsJob";
}
