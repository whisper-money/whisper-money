//! Queued jobs.

use laravel::prelude::*;
use laravel::queue::{Queueable, job};
use laravel::time::civil::Date;
use serde::{Deserialize, Serialize};

use laravel::str::Uuid;
use laravel::stream::TryStreamExt;
use laravel::validation::InvalidInput;
use laravel::{cache, db};

use crate::models::concerns::SoftDeletes;
use crate::models::{Account, AutomationRule, Transaction, User};
use crate::parity::PortOf;
use crate::services::automation_rules::applier::{self, apply_rule_actions_to_transactions};
use crate::services::automation_rules::{AutomationRuleService, EagerLoads};
use crate::services::historical_balances::{self, BalanceLine};
use crate::services::transaction_filters::{Checker, Source, re_evaluation_filters};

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
        let line = BalanceLine {
            start_date: self.start_date,
            start_amount: self.original_amount,
            current_amount: self.current_balance,
        };

        historical_balances::generate(&self.account, line, Some(self.from), Some(self.to)).await
    }
}

impl PortOf for GenerateHistoricalLoanBalancesJob {
    const PHP_CLASS: &'static str = "App\\Jobs\\GenerateHistoricalLoanBalancesJob";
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
}

#[job(tries = 3, backoff = 10.seconds())]
impl GenerateHistoricalRealEstateBalancesJob {
    async fn handle(self) -> laravel::Result<()> {
        let line = BalanceLine {
            start_date: self.purchase_date,
            start_amount: self.purchase_price,
            current_amount: self.current_value,
        };

        historical_balances::generate(&self.account, line, Some(self.from), Some(self.to)).await
    }
}

impl PortOf for GenerateHistoricalRealEstateBalancesJob {
    const PHP_CLASS: &'static str = "App\\Jobs\\GenerateHistoricalRealEstateBalancesJob";
}

/// Re-derives which budgets track transactions whose category or labels changed without a model
/// event (a mass update, a label sync): `App\Jobs\ReassignTransactionsToBudgets`.
///
/// Partial: queued where PHP queues it, but a no-op until `BudgetTransactionService` is ported.
/// TODO(B9): assign the rows in chunks of 200 with `assignTransactions($rows, notify)`.
// @parity job:App\Jobs\ReassignTransactionsToBudgets partial
#[derive(Queueable, Serialize)]
pub struct ReassignTransactionsToBudgets {
    pub transaction_ids: Vec<laravel::str::Uuid>,
    pub notify: bool,
}

#[job(tries = 3, backoff = 10.seconds())]
impl ReassignTransactionsToBudgets {
    async fn handle(self) -> laravel::Result<()> {
        Ok(())
    }
}

impl PortOf for ReassignTransactionsToBudgets {
    const PHP_CLASS: &'static str = "App\\Jobs\\ReassignTransactionsToBudgets";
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
    const PHP_CLASS: &'static str = "App\\Jobs\\ApplySingleAutomationRuleJob";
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
    const PHP_CLASS: &'static str = "App\\Jobs\\ReEvaluateTransactionRulesJob";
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
