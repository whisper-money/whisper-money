//! Queued jobs.

pub mod ai;
pub mod banking;
pub mod drip;
pub mod newsletters;
pub mod updates;

use std::time::Duration;

use laravel::model::{Relation, update};
use laravel::prelude::*;
use laravel::queue::{Attempt, IntoMiddleware, Queueable, job};
use laravel::str::Uuid;
use laravel::stream::TryStreamExt;
use laravel::time::civil::Date;
use laravel::validation::InvalidInput;
use laravel::{cache, db};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::enums::ImportStatus;
use crate::models::concerns::SoftDeletes;
use crate::models::{Account, AutomationRule, Budget, BudgetPeriod, Import, Transaction, User};
use crate::parity::PortOf;
use crate::queue::middleware::{ReleaseUniqueLock, WithoutOverlapping, dispatch_unique, release_unique_lock};
use crate::services::automation_rules::applier::{self, apply_rule_actions_to_transactions};
use crate::services::automation_rules::{AutomationRuleService, EagerLoads};
use crate::services::budget_transactions::BudgetTransactions;
use crate::services::forecast::matcher::ForecastMatcher;
use crate::services::forecast::recurring;
use crate::services::historical_balances::{self, BalanceLine};
use crate::services::imports::{self, undoer};
use crate::services::transaction_filters::{Checker, Source, re_evaluation_filters};
use crate::services::{error_tracking, forecast};
use crate::support::date_parsing::Moment;

/// The part of a loan's balance history older than the last twelve months, which the request
/// that recorded the loan leaves to the queue.
// @parity job:App\Jobs\GenerateHistoricalLoanBalancesJob
#[derive(Queueable, Serialize)]
pub struct GenerateHistoricalLoanBalancesJob {
    pub account: Account,
    pub original_amount: i64,
    pub start_date: Date,
    pub current_balance: i64,
    pub from: Date,
    pub to: Date,
}

#[job(tries = 3, backoff = 10.seconds())]
impl GenerateHistoricalLoanBalancesJob {
    async fn handle(self) -> laravel::Result<()> {
        let line = BalanceLine::from_day(self.start_date, self.original_amount, self.current_balance);

        historical_balances::generate(&self.account, line, Some(midnight(self.from)), Some(midnight(self.to))).await
    }
}

impl PortOf for GenerateHistoricalLoanBalancesJob {
    const STORED_CLASS: &'static str = "App\\Jobs\\GenerateHistoricalLoanBalancesJob";
}

/// The part of a property's value history older than the last twelve months, which the request
/// that created the account leaves to the queue.
// @parity job:App\Jobs\GenerateHistoricalRealEstateBalancesJob
#[derive(Queueable, Serialize)]
pub struct GenerateHistoricalRealEstateBalancesJob {
    pub account: Account,
    pub purchase_price: i64,
    pub purchase_date: Date,
    pub current_value: i64,
    pub from: Date,
    pub to: Date,
    /// The moment the value is drawn from when it isn't `purchase_date`'s midnight (a date sent
    /// with a time or an offset, as `Carbon::parse` reads it): the line starts and the queued
    /// part begins there.
    #[serde(default)]
    pub drawn_from: Option<Moment>,
}

#[job(tries = 3, backoff = 10.seconds())]
impl GenerateHistoricalRealEstateBalancesJob {
    async fn handle(self) -> laravel::Result<()> {
        let start = self.drawn_from.unwrap_or(midnight(self.purchase_date));
        let line = BalanceLine {
            start,
            ..BalanceLine::from_day(self.purchase_date, self.purchase_price, self.current_value)
        };
        let from = self.drawn_from.unwrap_or(midnight(self.from));

        historical_balances::generate(&self.account, line, Some(from), Some(midnight(self.to))).await
    }
}

/// A stored day as `Carbon::parse` reads it: midnight in UTC.
fn midnight(day: Date) -> Moment {
    Moment::midnight(day, 0)
}

impl PortOf for GenerateHistoricalRealEstateBalancesJob {
    const STORED_CLASS: &'static str = "App\\Jobs\\GenerateHistoricalRealEstateBalancesJob";
}

/// Re-derives which budgets track transactions whose category or labels changed without a model
/// event (a mass update, a label sync): `App\Jobs\ReassignTransactionsToBudgets`. Assigned in
/// chunks of 200, each one batch, with the budget emails when `notify`.
// @parity job:App\Jobs\ReassignTransactionsToBudgets
#[derive(Queueable, Serialize)]
pub struct ReassignTransactionsToBudgets {
    pub transaction_ids: Vec<laravel::str::Uuid>,
    pub notify: bool,
}

#[job(tries = 3, backoff = 10.seconds())]
impl ReassignTransactionsToBudgets {
    async fn handle(self) -> laravel::Result<()> {
        let mut service = BudgetTransactions::default();
        let mut chunks = Transaction::query()
            .filter(Transaction::id.is_in(self.transaction_ids) & Transaction::not_deleted())
            .order_by(Transaction::id)
            .with((Transaction::labels, Transaction::account))
            .chunk(200);

        while let Some(transactions) = chunks.try_next().await? {
            service.assign_transactions(transactions, self.notify).await?;
        }

        Ok(())
    }
}

impl PortOf for ReassignTransactionsToBudgets {
    const STORED_CLASS: &'static str = "App\\Jobs\\ReassignTransactionsToBudgets";
}

/// Applies one automation rule to the transactions it matched, for an apply too large to run in
/// the request, reporting its progress where the settings screen polls it:
/// `App\Jobs\ApplySingleAutomationRuleJob`.
// @parity job:App\Jobs\ApplySingleAutomationRuleJob
#[derive(Queueable, Serialize)]
pub struct ApplySingleAutomationRuleJob {
    pub rule: AutomationRule,
    #[serde(rename = "jobId")]
    pub job_id: String,
    #[serde(rename = "transactionIds")]
    pub transaction_ids: Vec<Uuid>,
    #[serde(rename = "onlyUncategorized")]
    pub only_uncategorized: bool,
}

#[job(tries = 1, timeout = 600.seconds())]
impl ApplySingleAutomationRuleJob {
    async fn handle(self) -> laravel::Result<()> {
        let key = Self::cache_key(self.rule.user_id, &self.job_id);
        let rule = applier::loaded(self.rule).await?;
        let mut progress = Progress {
            status: ProgressStatus::Processing,
            total: self.transaction_ids.len(),
            applied: Some(0),
            ..Progress::default()
        };
        progress.put(&key).await?;

        let mut pages = EagerLoads::ALL
            .on(Transaction::query().filter(
                Transaction::user_id.eq(rule.rule.user_id)
                    & Transaction::not_deleted()
                    & Transaction::id.is_in(self.transaction_ids),
            ))
            .with(Transaction::labels)
            .order_by(Transaction::id)
            .chunk(100);
        while let Some(page) = pages.try_next().await? {
            progress.updated += apply_rule_actions_to_transactions(&page, &rule, self.only_uncategorized).await?;
            progress.processed += page.len();
            progress.applied = Some(progress.processed);
            progress.put(&key).await?;
        }

        progress.status = ProgressStatus::Done;
        progress.put(&key).await
    }

    async fn failed(self, _error: &laravel::Error) -> laravel::Result<()> {
        fail_progress(&Self::cache_key(self.rule.user_id, &self.job_id), true).await
    }
}

impl ApplySingleAutomationRuleJob {
    /// `apply_automation_rule_job_{user}_{job}`: where a queued apply reports its progress.
    #[must_use]
    pub fn cache_key(user_id: Uuid, job_id: &str) -> String {
        format!("apply_automation_rule_job_{user_id}_{job_id}")
    }
}

impl PortOf for ApplySingleAutomationRuleJob {
    const STORED_CLASS: &'static str = "App\\Jobs\\ApplySingleAutomationRuleJob";
}

/// Where a queued apply or re-evaluation stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ProgressStatus {
    #[default]
    Pending,
    Processing,
    Done,
    Failed,
}

/// The progress of a queued apply or re-evaluation, as the client polls it.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct Progress {
    pub status: ProgressStatus,
    pub processed: usize,
    pub total: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub applied: Option<usize>,
    pub updated: usize,
}

impl Progress {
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

/// Marks a job's progress failed, keeping the counts it reached; only an apply job counts `applied`.
pub async fn fail_progress(key: &str, counts_applied: bool) -> laravel::Result<()> {
    let reached = Progress::get(key).await.unwrap_or_default();
    Progress {
        status: ProgressStatus::Failed,
        applied: counts_applied.then(|| reached.applied.unwrap_or_default()),
        ..reached
    }
    .put(key)
    .await
}

/// Runs the user's rules again over the ticked transactions, the ones the filters match, or all
/// of them: `App\Jobs\ReEvaluateTransactionRulesJob`. Re-evaluating history is an administrative
/// act, not spending, so the budget reassignment it queues raises no email.
// @parity job:App\Jobs\ReEvaluateTransactionRulesJob
#[derive(Queueable, Serialize)]
pub struct ReEvaluateTransactionRulesJob {
    pub user: User,
    #[serde(rename = "jobId")]
    pub job_id: String,
    #[serde(rename = "transactionIds")]
    pub transaction_ids: Option<Vec<Uuid>>,
    pub filters: Option<serde_json::Map<String, serde_json::Value>>,
}

#[job(tries = 1, timeout = 600.seconds())]
impl ReEvaluateTransactionRulesJob {
    async fn handle(self) -> laravel::Result<()> {
        let key = Self::cache_key(self.user.id, &self.job_id);
        let selection = self.selection().await?;
        let mut progress = Progress {
            status: ProgressStatus::Processing,
            total: usize::try_from(Transaction::query().filter(selection.clone()).count().await?)?,
            ..Progress::default()
        };
        progress.put(&key).await?;

        let mut service = AutomationRuleService::default();
        let mut after: Option<Uuid> = None;
        loop {
            let page_filter = after.map_or_else(|| selection.clone(), |id| selection.clone() & Transaction::id.gt(id));
            let page = EagerLoads::ALL
                .on(Transaction::query().filter(page_filter))
                .with(Transaction::labels)
                .order_by(Transaction::id)
                .limit(100)
                .get()
                .await?;
            let Some(last) = page.last() else {
                break;
            };
            after = Some(last.id);

            let mut reassign = Vec::new();
            for mut transaction in page {
                let before = (
                    transaction.category_id,
                    sorted_label_ids(&transaction),
                    transaction.notes.clone(),
                );
                if service.apply_rules(&mut transaction, false).await? {
                    reassign.push(transaction.id);
                }
                if refreshed_outcome(&transaction).await? != before {
                    progress.updated += 1;
                }
                progress.processed += 1;
                progress.put(&key).await?;
            }

            if !reassign.is_empty() {
                ReassignTransactionsToBudgets {
                    transaction_ids: reassign,
                    notify: false,
                }
                .dispatch()
                .await?;
            }
        }

        progress.status = ProgressStatus::Done;
        progress.put(&key).await
    }

    async fn failed(self, _error: &laravel::Error) -> laravel::Result<()> {
        fail_progress(&Self::cache_key(self.user.id, &self.job_id), false).await
    }
}

impl ReEvaluateTransactionRulesJob {
    /// `re_evaluate_rules_job_{user}_{job}`: where a re-evaluation reports its progress.
    #[must_use]
    pub fn cache_key(user_id: Uuid, job_id: &str) -> String {
        format!("re_evaluate_rules_job_{user_id}_{job_id}")
    }

    async fn selection(&self) -> laravel::Result<db::Condition> {
        let owned = Transaction::user_id.eq(self.user.id) & Transaction::not_deleted();
        if let Some(ids) = &self.transaction_ids {
            return Ok(owned & Transaction::id.is_in(ids.clone()));
        }
        let Some(filters) = &self.filters else {
            return Ok(owned);
        };

        let mut errors = InvalidInput::new();
        let mut check = Checker::new(&mut errors, Source::Json);
        Ok(match re_evaluation_filters(&mut check, filters, self.user.id) {
            Some(filters) => owned & filters.condition().await?,
            None => owned & Transaction::id.is_in(Vec::<Uuid>::new()),
        })
    }
}

impl PortOf for ReEvaluateTransactionRulesJob {
    const STORED_CLASS: &'static str = "App\\Jobs\\ReEvaluateTransactionRulesJob";
}

/// The labels a transaction was loaded with, sorted for comparison.
fn sorted_label_ids(transaction: &Transaction) -> Vec<Uuid> {
    let mut ids: Vec<Uuid> = transaction
        .labels
        .try_loaded()
        .unwrap_or_default()
        .iter()
        .map(|label| label.id)
        .collect();
    ids.sort();
    ids
}

/// What a rule can change on a transaction, read again after the rules ran (PHP's `refresh()`,
/// which fails when the row is gone): its category, its labels and its notes.
async fn refreshed_outcome(transaction: &Transaction) -> laravel::Result<(Option<Uuid>, Vec<Uuid>, Option<String>)> {
    let mut fresh = Transaction::query()
        .filter(Transaction::id.eq(transaction.id))
        .first()
        .await?
        .or_abort(500)?;
    std::slice::from_mut(&mut fresh).load(Transaction::labels).await?;
    let labels = sorted_label_ids(&fresh);

    Ok((fresh.category_id, labels, fresh.notes))
}

/// Backfills a budget period with the transactions already dated in it, then clears its
/// `processing_historical` flag, which keeps the budget page spinning:
/// `App\Jobs\AssignHistoricalTransactionsToBudget`.
// @parity job:App\Jobs\AssignHistoricalTransactionsToBudget
#[derive(Queueable, Serialize)]
pub struct AssignHistoricalTransactionsToBudget {
    pub budget: Budget,
    pub period: BudgetPeriod,
}

#[job(queue = "budgets", tries = 3, backoff = 10.seconds())]
impl AssignHistoricalTransactionsToBudget {
    async fn handle(self) -> laravel::Result<()> {
        // Re-read as PHP's `SerializesModels` does: the period may have moved since the dispatch.
        let period = BudgetPeriod::query()
            .filter(BudgetPeriod::id.eq(self.period.id))
            .first_or_fail()
            .await?;
        let count = BudgetTransactions::default()
            .assign_historical_transactions_to_period(&period)
            .await?;
        clear_processing_flag(self.period.id).await?;
        tracing::info!(
            budget_id = %self.budget.id,
            budget_period_id = %self.period.id,
            user_id = %self.budget.user_id,
            "Assigned {count} historical transactions to budget period"
        );

        Ok(())
    }

    /// Out of tries, the flag is cleared anyway: left set, the page would spin forever.
    async fn failed(self, _error: &laravel::Error) -> laravel::Result<()> {
        clear_processing_flag(self.period.id).await
    }
}

impl PortOf for AssignHistoricalTransactionsToBudget {
    const STORED_CLASS: &'static str = "App\\Jobs\\AssignHistoricalTransactionsToBudget";
}

/// Re-derives a user's running catch-all periods over `from..=to` after what the other budgets
/// claim there changed (a budget created, deleted or archived), one rebuild per user at a time:
/// `App\Jobs\RebuildCatchAllBudgetPeriods`. Dates are `Y-m-d`, as PHP passes them.
// @parity job:App\Jobs\RebuildCatchAllBudgetPeriods
#[derive(Queueable, Serialize)]
pub struct RebuildCatchAllBudgetPeriods {
    pub user_id: String,
    pub from: String,
    pub to: String,
}

// Waiting behind another rebuild releases the job, which spends a try: it is retried for a while
// instead, and fails after three genuine errors (PHP's `retryUntil` and `$maxExceptions`).
#[job(queue = "budgets", retry_for = 15.minutes(), max_errors = 3, backoff = 10.seconds())]
impl RebuildCatchAllBudgetPeriods {
    fn middleware(&self) -> impl IntoMiddleware {
        WithoutOverlapping::new::<Self>(&self.user_id)
            .release_after(Duration::from_secs(10))
            .expire_after(Duration::from_secs(600))
    }

    async fn handle(self) -> laravel::Result<()> {
        let (Some(from), Some(to)) = (parse_day(&self.from), parse_day(&self.to)) else {
            return Err(laravel::Error::msg(format!(
                "Unreadable rebuild range {}..{}",
                self.from, self.to
            )));
        };
        let user_id =
            laravel::str::Uuid::parse_str(&self.user_id).map_err(|error| laravel::Error::msg(error.to_string()))?;
        let periods = BudgetPeriod::query()
            .filter(
                BudgetPeriod::overlapping(from, to)
                    & BudgetPeriod::budget.exists_where(
                        Budget::user_id.eq(user_id)
                            & Budget::is_catch_all.eq(true)
                            & Budget::archived_at.is_null()
                            & Budget::not_deleted(),
                    ),
            )
            .get()
            .await?;

        let mut service = BudgetTransactions::default();
        for period in periods {
            // The flag is taken only when the period's own backfill doesn't hold it, so only
            // whoever set it clears it.
            let holds_flag = update!(BudgetPeriod::query()
            .filter(BudgetPeriod::id.eq(period.id) & BudgetPeriod::processing_historical.eq(false))
            {
                processing_historical: true,
            })
            .await?
                == 1;
            let rebuilt = service.rebuild_catch_all_period(&period).await;
            if holds_flag {
                clear_processing_flag(period.id).await?;
            }
            rebuilt?;
        }

        Ok(())
    }
}

impl PortOf for RebuildCatchAllBudgetPeriods {
    const STORED_CLASS: &'static str = "App\\Jobs\\RebuildCatchAllBudgetPeriods";
}

async fn clear_processing_flag(period_id: laravel::str::Uuid) -> laravel::Result<()> {
    update!(BudgetPeriod::query().filter(BudgetPeriod::id.eq(period_id)) {
        processing_historical: false,
    })
    .await?;

    Ok(())
}

/// `Carbon::parse()` of a date, or of a date-time whose day is all that matters here.
fn parse_day(value: &str) -> Option<Date> {
    value.get(..10)?.parse().ok()
}

/// Writes a staged full import: `App\Jobs\ProcessFullImportJob`. A large file takes several runs:
/// each writes movements for a few minutes and dispatches the next, which carries on from the
/// chunks still staged.
// @parity job:App\Jobs\ProcessFullImportJob
#[derive(Queueable, Serialize)]
pub struct ProcessFullImportJob {
    pub import: Import,
}

#[job(tries = 3, backoff = [10.seconds(), 60.seconds()], timeout = 600.seconds())]
impl ProcessFullImportJob {
    async fn handle(self, attempt: &Attempt) -> laravel::Result<()> {
        let mut import = self.import;
        error_tracking::set_tag("full_import_id", import.id);

        // Processing without resolved accounts means an earlier attempt died while creating
        // them: running the preparation again would create them twice.
        if import.status == ImportStatus::Processing && import.plan_at("resolved").is_none() {
            attempt.fail(laravel::Error::msg(imports::HALF_PREPARED));
            return Ok(());
        }

        let finished = match imports::run(&mut import, imports::TRANSACTIONS_SECONDS_PER_RUN, attempt.number()).await {
            Ok(finished) => finished,
            // Before the accounts and categories are resolved, a retry could only end in the
            // fail-fast above and bury the real cause: the job fails now, with the error itself.
            Err(error) if !is_resolved(import.id).await? => {
                attempt.fail(error);
                return Ok(());
            }
            Err(error) => return Err(error),
        };

        if !finished {
            let import = import.fresh().await?.unwrap_or(import);
            let stats = import.stats.clone().unwrap_or_default();
            let count = |name: &str| stats["transactions"][name].as_i64().unwrap_or(0);
            imports::log!(
                warn,
                import,
                attempt = attempt.number(),
                processed = count("processed"),
                total = count("total"),
                "Full import resumed"
            );
            Self { import }.dispatch().await?;
            return Ok(());
        }

        // The history arrived in bulk: the charges kept for the space are worked out again.
        match import.space_id {
            Some(space_id) => recurring::forget(import.user_id, space_id).await,
            None => Ok(()),
        }
    }

    /// Whatever the import wrote before failing stays linked to it, which is what lets Settings
    /// undo it.
    async fn failed(self, error: &laravel::Error, attempt: &Attempt) -> laravel::Result<()> {
        let Some(mut import) = self.import.fresh().await? else {
            return Ok(());
        };
        if !ImportStatus::RUNNING.contains(&import.status) {
            return Ok(());
        }

        let reason = failure_reason(error);
        let (exception, message) = reason.split_once(": ").unwrap_or((&reason, ""));
        let stats = import.stats.clone().unwrap_or_default();
        imports::log!(
            error,
            import,
            attempt = attempt.number(),
            stage = stats["stage"].as_str(),
            exception,
            error_message = message,
            "Full import failed"
        );
        imports::finish(&mut import, ImportStatus::Failed, Some(reason)).await?;

        Ok(())
    }
}

impl PortOf for ProcessFullImportJob {
    const STORED_CLASS: &'static str = "App\\Jobs\\ProcessFullImportJob";
}

/// Undoes an import Settings claimed for it, taking its rows back out of the user's data. One undo
/// per import at a time (`ShouldBeUnique`).
// @parity job:App\Jobs\UndoImportJob
#[derive(Queueable, Serialize)]
pub struct UndoImportJob {
    pub import: Import,
}

#[job(tries = 3, backoff = [10.seconds(), 60.seconds()], timeout = 600.seconds())]
impl UndoImportJob {
    fn middleware(&self) -> impl IntoMiddleware {
        ReleaseUniqueLock::new::<Self>(self.import.id)
    }

    async fn handle(self, _attempt: &Attempt) -> laravel::Result<()> {
        let mut import = self.import;
        error_tracking::set_tag("full_import_id", import.id);
        if import.status != ImportStatus::Undoing || import.undone_at.is_some() {
            return Ok(());
        }

        undoer::undo(&mut import).await
    }

    async fn failed(self, error: &laravel::Error, attempt: &Attempt) -> laravel::Result<()> {
        // Freed first, as PHP does: once the import is back, another undo may be asked for at once,
        // and it would be left out while the lock is held.
        let freed = release_unique_lock::<Self>(self.import.id).await;
        self.give_back(error, attempt.number()).await?;

        freed
    }
}

impl UndoImportJob {
    /// Queues the undo of an import just claimed for it.
    ///
    /// # Errors
    ///
    /// Fails when the lock or the queue can't be reached, and the lock is free again then; or when
    /// the lock is taken, as nothing is queued then.
    pub async fn dispatch_for(import: Import) -> laravel::Result<()> {
        let id = import.id;
        if dispatch_unique(Self { import }, id, Duration::ZERO).await?.is_none() {
            return Err(laravel::Error::msg("the lock of the import's undo is taken"));
        }

        Ok(())
    }

    /// The import goes back to how it was, so it can be undone again; why the undo broke off
    /// stays with it for whoever investigates, and the client only learns that it did.
    async fn give_back(self, error: &laravel::Error, attempt: u32) -> laravel::Result<()> {
        let Some(mut import) = self.import.fresh().await? else {
            return Ok(());
        };
        if import.status != ImportStatus::Undoing {
            return Ok(());
        }

        let reason = failure_reason(error);
        let (exception, message) = reason.split_once(": ").unwrap_or((&reason, ""));
        // The error itself could quote what the user imported.
        imports::log!(
            error,
            import,
            attempt,
            exception,
            error_message = message,
            "Full import undo failed"
        );
        undoer::give_back(&mut import, reason).await
    }
}

impl PortOf for UndoImportJob {
    const STORED_CLASS: &'static str = "App\\Jobs\\UndoImportJob";
}

async fn is_resolved(import_id: Uuid) -> laravel::Result<bool> {
    let plan: Option<Option<Value>> = Import::query()
        .filter(Import::id.eq(import_id))
        .value(Import::plan)
        .await?;

    Ok(plan.flatten().is_some_and(|plan| plan.get("resolved").is_some()))
}

/// `ImportFailure::describe`: enough to find the cause, nothing from the user's data. A failed
/// query's message spells out its SQL and can quote a bound value, so of one only its SQLSTATE and
/// driver code are kept.
///
/// Partial: a Rust error has no PHP class and its message may quote the row or plan value it
/// choked on, where PHP's rarely does. Only the importer's own messages are kept, as the
/// `RuntimeException` they are in PHP; anything else gets a fixed one.
pub fn failure_reason(error: &laravel::Error) -> String {
    let database = error
        .chain()
        .find_map(|cause| cause.downcast_ref::<laravel::db::DatabaseError>());
    if let Some(database) = database {
        let server = database.as_server_error();
        let code = server.and_then(|server| server.code.clone()).unwrap_or_default();
        let errno = server
            .and_then(|server| server.mysql_errno)
            .map_or_else(String::new, |errno| format!(" ({errno})"));

        return format!("Illuminate\\Database\\QueryException: SQLSTATE[{code}]{errno}");
    }

    let message = error.to_string();
    let message = if imports::FAILURE_MESSAGES.contains(&message.as_str()) {
        message.as_str()
    } else {
        "The import hit an unexpected error."
    };

    format!("RuntimeException: {message}")
}

/// Pairs a batch of transactions with the forecast occurrences they paid: the bulk counterpart of
/// [`MatchTransactionToForecast`], for the rows a full import writes
/// (`App\Jobs\MatchTransactionsToForecast`). Transactions that already have a pairing are left
/// alone, so a retry changes nothing twice, and owners without the `Forecast` flag or without a
/// forecast line are skipped.
// @parity job:App\Jobs\MatchTransactionsToForecast
#[derive(Queueable, Serialize)]
pub struct MatchTransactionsToForecast {
    pub transaction_ids: Vec<Uuid>,
}

#[job(tries = 3, backoff = 10.seconds())]
impl MatchTransactionsToForecast {
    async fn handle(self) -> laravel::Result<()> {
        let owner_ids: Vec<Uuid> = Transaction::query()
            .filter(Transaction::id.is_in(self.transaction_ids.clone()) & Transaction::not_deleted())
            .pluck(Transaction::user_id)
            .await?;
        let owners = User::query()
            .filter(User::id.is_in(owner_ids) & User::not_deleted())
            .get()
            .await?;
        let mut audience = Vec::new();
        for owner in &owners {
            if forecast::audience::matches_transactions_of(owner).await? {
                audience.push(owner.id);
            }
        }
        if audience.is_empty() {
            return Ok(());
        }

        // In id order, as PHP's `chunkById()`: which of two payments takes a contested occurrence
        // depends on it.
        let mut ids = self.transaction_ids;
        ids.sort_unstable();
        ids.dedup();
        let mut matcher = ForecastMatcher::default();
        for ids in ids.chunks(200) {
            let transactions = forecast::matcher::transactions_to_match(ids, &audience).await?;
            matcher.match_unmatched(&transactions).await?;
        }

        Ok(())
    }
}

impl PortOf for MatchTransactionsToForecast {
    const STORED_CLASS: &'static str = "App\\Jobs\\MatchTransactionsToForecast";
}

/// The queued half of `App\Listeners\MatchTransactionToForecast`: pairs a new or edited
/// transaction with the forecast occurrence it paid. Queued by
/// [`crate::listeners::match_transaction_to_forecast`] only for the forecast's audience, as PHP's
/// `shouldQueue()` decides, and recorded by the queue fakes as PHP's `CallQueuedListener`, so it
/// has no `PortOf` of its own: its parity marker is the listener's. Without `tries` or `backoff`,
/// as PHP's listener.
#[derive(Queueable, Serialize)]
pub struct MatchTransactionToForecast {
    pub transaction_id: Uuid,
}

#[job]
impl MatchTransactionToForecast {
    async fn handle(self) -> laravel::Result<()> {
        let Some(transaction) = Transaction::query()
            .filter(Transaction::id.eq(self.transaction_id))
            .first()
            .await?
        else {
            return Ok(());
        };
        // Checked again: the flag or the lines may have changed while queued.
        if !forecast::audience::matches_transaction(&transaction).await? {
            return Ok(());
        }

        ForecastMatcher::default().rematch(transaction.id).await?;

        Ok(())
    }
}

/// Sends the forecast alert email from the `emails` queue, with the mailable's own retries
/// (`$tries = 5`, `$backoff = [2, 5, 10, 30]`), and hands the alerts it was claimed for back when
/// it gives up, so the next refresh tells about them again. PHP queues `App\Mail\ForecastAlertEmail`
/// itself and does this in its `failed()`; a queued Rust mailable has no such hook.
#[derive(Queueable, Serialize)]
pub struct SendForecastAlertEmail {
    pub to_email: String,
    pub to_name: String,
    pub email: crate::mail::ForecastAlertEmail,
}

#[job(queue = "emails", tries = 5, backoff = [2.seconds(), 5.seconds(), 10.seconds(), 30.seconds()])]
impl SendForecastAlertEmail {
    fn middleware(&self) -> impl IntoMiddleware {
        crate::queue::middleware::rate_limited_emails()
    }

    async fn handle(self) -> laravel::Result<()> {
        laravel::mail::to((self.to_email.as_str(), self.to_name.as_str()))
            .send(self.email)
            .await?;

        Ok(())
    }

    async fn failed(self, _error: &laravel::Error) -> laravel::Result<()> {
        forecast::alert_notifier::release(&self.email.alert_ids).await
    }
}

/// Sends the monthly savings goal reminder from the `emails` queue, with the mailable's own retries
/// (`$tries = 5`, `$backoff = [2, 5, 10, 30]`), and hands the goals' periods back when it gives up,
/// so the next hourly run sends it again. PHP queues `App\Mail\MonthlySavingsGoalReminderEmail`
/// itself and does this in its `failed()`; a queued Rust mailable has no such hook. A user who left
/// meanwhile fails it, as PHP's mailable fails restoring its `User`, and their goals are handed back.
#[derive(Queueable, Serialize)]
pub struct SendMonthlySavingsGoalReminderEmail {
    pub user_id: Uuid,
    pub to_email: String,
    pub email: crate::mail::MonthlySavingsGoalReminderEmail,
}

#[job(queue = "emails", tries = 5, backoff = [2.seconds(), 5.seconds(), 10.seconds(), 30.seconds()])]
impl SendMonthlySavingsGoalReminderEmail {
    fn middleware(&self) -> impl IntoMiddleware {
        crate::queue::middleware::rate_limited_emails()
    }

    async fn handle(self) -> laravel::Result<()> {
        let present = User::query()
            .filter(User::id.eq(self.user_id) & User::not_deleted())
            .exists()
            .await?;
        if !present {
            return Err(laravel::Error::msg("the reminder's user no longer exists"));
        }

        laravel::mail::to((self.to_email.as_str(), self.email.user_name.as_str()))
            .send(self.email)
            .await?;

        Ok(())
    }

    async fn failed(self, _error: &laravel::Error) -> laravel::Result<()> {
        crate::services::savings_goals::notifier::release_reminders(&self.email.period_ids).await
    }
}
