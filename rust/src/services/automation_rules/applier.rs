//! `App\Services\AutomationRuleApplier` for the settings screen: applies an existing rule to the
//! transactions already in the database (rules otherwise only run on new ones). Resolving the
//! matches evaluates the rule row by row, so the id list is cached for the preview and the apply
//! that follows it.
//!
//! Partial: `applyInSpace` and the space-scoped matches, for the MCP `apply_automation_rule` tool
//! and `/api/v1/automation-rules/{id}/apply`, come with those.

use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::stream::TryStreamExt;
use std::collections::HashSet;

use laravel::{cache, db};

use super::{EagerLoads, Rule, appended_note, loaded_label_ids, rule_note};
use crate::enums::CategorySource;
use crate::jobs::{ApplySingleAutomationRuleJob, Progress, ProgressStatus, ReassignTransactionsToBudgets};
use crate::models::concerns::SoftDeletes;
use crate::models::{AutomationRule, Transaction};

/// Match counts at or below this are applied inline; larger ones go to the queue.
pub const SYNC_THRESHOLD: usize = 100;

const MATCHES_CACHE_TTL_MINUTES: i64 = 15;

/// How many transaction ids ride in one reassignment job.
const REASSIGN_BATCH_SIZE: usize = 500;

fn matches_cache_key(rule: &AutomationRule, only_uncategorized: bool) -> String {
    let stamp = rule.updated_at.map_or(0, |updated_at| updated_at.as_second());

    format!(
        "automation_rule_matches:{}:{}:{}:{stamp}",
        rule.user_id,
        rule.id,
        u8::from(only_uncategorized)
    )
}

/// The ids of the owner's transactions the rule matches, newest first: `matchingIds`.
///
/// # Errors
///
/// Fails when the transactions can't be read or the list cached.
pub async fn matching_ids(rule: &Rule, only_uncategorized: bool) -> laravel::Result<Vec<Uuid>> {
    let key = matches_cache_key(&rule.rule, only_uncategorized);
    if let Ok(Some(ids)) = cache::get::<Vec<Uuid>>(&key).await {
        return Ok(ids);
    }

    let mut query = rule
        .eager_loads()
        .on(Transaction::query().filter(Transaction::user_id.eq(rule.rule.user_id) & Transaction::not_deleted()));
    if only_uncategorized && rule.rule.action_category_id.is_none() {
        query = query.with(Transaction::labels);
    }

    let mut ids = Vec::new();
    let mut pages = query
        .order_by(Transaction::transaction_date.desc())
        .order_by(Transaction::created_at.desc())
        .chunk(500);
    while let Some(page) = pages.try_next().await? {
        ids.extend(
            page.iter()
                .filter(|transaction| !(only_uncategorized && rule.skips_for_only_uncategorized(transaction)))
                .filter(|transaction| rule.matches(transaction))
                .map(|transaction| transaction.id),
        );
    }
    ids = unique(ids.iter());

    cache::put(&key, &ids, MATCHES_CACHE_TTL_MINUTES.minutes()).await?;

    Ok(ids)
}

/// Forgets both cached match lists: an apply over every match also categorizes ids the "only
/// uncategorized" list still holds.
///
/// # Errors
///
/// Fails when the cache can't be written.
pub async fn forget_matches(rule: &AutomationRule) -> laravel::Result<()> {
    cache::forget(&matches_cache_key(rule, true)).await?;
    cache::forget(&matches_cache_key(rule, false)).await?;

    Ok(())
}

/// The owner's transactions among `ids`, with what applying a rule reads.
///
/// # Errors
///
/// Fails when they can't be read.
pub async fn transactions_to_apply(rule: &AutomationRule, ids: &[Uuid]) -> laravel::Result<Vec<Transaction>> {
    EagerLoads::ALL
        .on(Transaction::query().filter(
            Transaction::user_id.eq(rule.user_id) & Transaction::not_deleted() & Transaction::id.is_in(ids.to_vec()),
        ))
        .with(Transaction::labels)
        .get()
        .await
}

/// Applies the rule's actions to the matched transactions now: `applyNow`. Returns how many it
/// went over and how many it changed.
///
/// # Errors
///
/// Fails when the transactions can't be read or written.
pub async fn apply_now(rule: &Rule, ids: &[Uuid], only_uncategorized: bool) -> laravel::Result<(usize, usize)> {
    let transactions = transactions_to_apply(&rule.rule, ids).await?;
    let updated = apply_rule_actions_to_transactions(&transactions, rule, only_uncategorized).await?;
    forget_matches(&rule.rule).await?;

    Ok((transactions.len(), updated))
}

/// Hands the matched transactions to the queue, returning the job id the client polls: `queue`.
///
/// # Errors
///
/// Fails when the progress can't be stored or the job queued.
pub async fn queue(rule: AutomationRule, ids: Vec<Uuid>, only_uncategorized: bool) -> laravel::Result<String> {
    let job_id = laravel::str::uuid().to_string();
    Progress {
        status: ProgressStatus::Pending,
        total: ids.len(),
        applied: Some(0),
        ..Progress::default()
    }
    .put(&ApplySingleAutomationRuleJob::cache_key(rule.user_id, &job_id))
    .await?;

    ApplySingleAutomationRuleJob {
        rule: rule.clone(),
        job_id: job_id.clone(),
        transaction_ids: ids,
        only_uncategorized,
    }
    .dispatch()
    .await?;
    forget_matches(&rule).await?;

    Ok(job_id)
}

/// The rule with its labels, ready to evaluate and apply.
///
/// # Errors
///
/// Fails when the labels can't be read.
pub async fn loaded(mut rule: AutomationRule) -> laravel::Result<Rule> {
    std::slice::from_mut(&mut rule).load(AutomationRule::labels).await?;

    Ok(Rule::new(rule))
}

/// Applies a rule's actions to a set of transactions in bulk (`applyRuleActionsToTransactions`),
/// returning how many it changed. With `only_uncategorized`, the set is filtered again here, so a
/// transaction categorized since the matches were listed keeps its category. The transactions
/// come with their labels loaded.
///
/// # Errors
///
/// Fails when the changes can't be written or the reassignment queued.
pub async fn apply_rule_actions_to_transactions(
    transactions: &[Transaction],
    rule: &Rule,
    only_uncategorized: bool,
) -> laravel::Result<usize> {
    let transactions: Vec<&Transaction> = transactions
        .iter()
        .filter(|transaction| !only_uncategorized || !rule.skips_for_only_uncategorized(transaction))
        .collect();
    if transactions.is_empty() {
        return Ok(0);
    }

    let categorized = apply_category_in_bulk(&transactions, &rule.rule).await?;
    let noted = apply_note_in_bulk(&transactions, &rule.rule).await?;
    let labelled = apply_labels_in_bulk(&transactions, rule).await?;

    for batch in unique(categorized.iter().chain(&labelled)).chunks(REASSIGN_BATCH_SIZE) {
        ReassignTransactionsToBudgets {
            transaction_ids: batch.to_vec(),
            notify: false,
        }
        .dispatch()
        .await?;
    }

    Ok(unique(categorized.iter().chain(&noted).chain(&labelled)).len())
}

fn unique<'a>(ids: impl Iterator<Item = &'a Uuid>) -> Vec<Uuid> {
    let mut seen = HashSet::new();
    ids.filter(|id| seen.insert(**id)).copied().collect()
}

async fn apply_category_in_bulk(transactions: &[&Transaction], rule: &AutomationRule) -> laravel::Result<Vec<Uuid>> {
    let Some(category_id) = rule.action_category_id else {
        return Ok(Vec::new());
    };
    let ids: Vec<Uuid> = transactions
        .iter()
        .filter(|transaction| transaction.category_id != Some(category_id))
        .map(|transaction| transaction.id)
        .collect();
    if ids.is_empty() {
        return Ok(ids);
    }

    Transaction::query()
        .filter(Transaction::id.is_in(ids.clone()) & Transaction::not_deleted())
        .update()
        .category_id(Some(category_id))
        .category_source(Some(CategorySource::Rule))
        .categorized_by_rule_id(Some(rule.id))
        .await?;

    Ok(ids)
}

async fn apply_note_in_bulk(transactions: &[&Transaction], rule: &AutomationRule) -> laravel::Result<Vec<Uuid>> {
    let Some(note) = rule_note(rule) else {
        return Ok(Vec::new());
    };

    let mut ids = Vec::new();
    for transaction in transactions {
        let Some(notes) = appended_note(transaction.notes.as_deref(), note) else {
            continue;
        };
        let mut transaction = (*transaction).clone();
        transaction.update().notes(Some(notes)).quietly().await?;
        ids.push(transaction.id);
    }

    Ok(ids)
}

/// Links the rule's labels each transaction's loaded labels lack, in one insert that skips links
/// already there (a deleted label's, which the loaded labels leave out).
async fn apply_labels_in_bulk(transactions: &[&Transaction], rule: &Rule) -> laravel::Result<Vec<Uuid>> {
    let label_ids = rule.assignable_label_ids();
    if label_ids.is_empty() {
        return Ok(Vec::new());
    }

    let now = laravel::now().timestamp();
    let mut rows = Vec::new();
    let mut ids = Vec::new();
    for transaction in transactions {
        let carried = loaded_label_ids(transaction);
        for label_id in label_ids.iter().filter(|id| !carried.contains(id)) {
            rows.push(db::values! {
                id: laravel::str::uuid(),
                label_id: *label_id,
                transaction_id: transaction.id,
                created_at: now,
                updated_at: now,
            });
            ids.push(transaction.id);
        }
    }
    if !rows.is_empty() {
        db::table("label_transaction").insert_or_ignore(rows).await?;
    }

    Ok(ids)
}
