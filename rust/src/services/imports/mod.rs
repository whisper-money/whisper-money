//! `App\Services\Imports\FullImporter`: runs a full import from another app once the browser has
//! staged all of it, in the only order that works: wipe (when asked), accounts, categories parents
//! first, movements, balances, archiving the new accounts marked as no longer in use, and the
//! decision on what stays uncategorized.
//!
//! The movements can take longer than one job may run: [`run`] returns `false` when it stopped at
//! its deadline, and the job dispatches the next run, which picks up the accounts and categories
//! the first one resolved from the import's plan. Each stage is written to the import row as it
//! starts, which is what the progress screen polls.

pub mod accounts;
pub mod banks;
pub mod categories;
pub mod presenter;
pub mod rows;
pub mod undoer;
pub mod wiper;

use laravel::time::{Timestamp, ToSpan};
use serde::Serialize;
use serde_json::{Value, json};

use crate::enums::{ImportAiStatus, ImportChunkKind, ImportMode, ImportStage, ImportStatus};
use crate::jobs::ai::CategorizeImportedTransactionsJob;
use crate::models::concerns::SoftDeletes;
use crate::models::{Import, Transaction, User};
use crate::services::ai::gate;

/// Logs a line about an import with what every one of them carries: `Import::logContext()`, ids and
/// counts only, never anything the user's file said.
macro_rules! log {
    ($level:ident, $import:expr, $($rest:tt)+) => {{
        let import: &$crate::models::Import = &$import;
        tracing::$level!(
            import_id = %import.id,
            user_id = %import.user_id,
            space_id = import.space_id.map(tracing::field::display),
            source = $crate::services::imports::text(import.source),
            mode = $crate::services::imports::text(import.mode),
            $($rest)+
        )
    }};
}
pub(crate) use log;

/// An enum as the database and PHP's logs write it.
pub(crate) fn text(value: impl Serialize) -> String {
    json!(value).as_str().unwrap_or_default().to_owned()
}

/// Why a retry gives up on an import that died while it created its accounts and categories.
pub const HALF_PREPARED: &str = "The import stopped while it was preparing its accounts and categories.";

/// The importer's own failures, the only messages a failed import keeps word for word.
pub const FAILURE_MESSAGES: [&str; 2] = [HALF_PREPARED, accounts::MAPPED_ACCOUNT_GONE];

/// How long one run writes movements before handing over to a fresh job.
pub const TRANSACTIONS_SECONDS_PER_RUN: i64 = 240;

/// Runs the import, or carries on with it. Returns whether it is finished. `attempt` is the job
/// attempt running it, for the logs.
pub async fn run(import: &mut Import, transaction_seconds: i64, attempt: u32) -> laravel::Result<bool> {
    if !ImportStatus::RUNNING.contains(&import.status) {
        return Ok(true);
    }

    if import.plan_at("resolved").is_none() && !prepare(import, attempt).await? {
        return Ok(true);
    }

    let account_map = accounts::AccountMap::from_value(import.plan_at("resolved.accounts")).await?;
    let category_ids: categories::CategoryIds = import
        .plan_at("resolved.categories")
        .and_then(Value::as_object)
        .map(|ids| {
            ids.iter()
                .filter_map(|(key, id)| Some((key.clone(), id.as_str()?.parse().ok()?)))
                .collect()
        })
        .unwrap_or_default();

    import.record_stage(ImportStage::Transactions).await?;
    let deadline: Timestamp = laravel::now().timestamp() + transaction_seconds.seconds();
    if !rows::write_transactions(import, &account_map, &category_ids, deadline).await? {
        return Ok(false);
    }

    import.record_stage(ImportStage::Balances).await?;
    rows::write_balances(import, &account_map).await?;
    accounts::archive_marked(import, &account_map).await?;

    import.record_stage(ImportStage::Ai).await?;
    let ai_status = decide_ai(import).await?;

    let closed = finish(import, ImportStatus::Completed, None).await?;
    // Only once the import is closed, so the pass never starts on an import still running.
    if closed && ai_status == ImportAiStatus::Queued {
        CategorizeImportedTransactionsJob::dispatch_for(import.clone()).await?;
    }

    Ok(true)
}

/// Closes a running import, one way or the other. The staged rows and the plan held the user's file
/// in the meantime and aren't kept past this. `false`, with nothing touched, when it no longer was
/// running.
pub async fn finish(import: &mut Import, status: ImportStatus, error: Option<String>) -> laravel::Result<bool> {
    let finished_at = Timestamp::from_second(laravel::now().timestamp().as_second())?;
    let closed = import
        .transition(ImportStatus::RUNNING, status, |update| {
            update.finished_at(Some(finished_at)).plan(None::<Value>).error(error)
        })
        .await?;
    if !closed {
        return Ok(false);
    }
    import.record_stage(ImportStage::Done).await?;
    import.chunks().delete().await?;

    let stats = import.stats.clone().unwrap_or(Value::Null);
    let count = |stage: &str, name: &str| stats[stage][name].as_i64().unwrap_or(0);
    log!(
        info,
        import,
        status = text(status),
        imported = count("transactions", "imported"),
        skipped_duplicates = count("transactions", "duplicates"),
        banks_created = count("accounts", "banks_created"),
        categories_created = count("categories", "created"),
        categories_matched = count("categories", "matched"),
        balances_imported = count("balances", "imported"),
        ai_status = stats["ai"]["status"].as_str(),
        duration_seconds = import
            .started_at
            .map(|started_at| finished_at.as_second() - started_at.as_second()),
        "Full import finished"
    );

    Ok(true)
}

/// Everything before the movements, done once: the wipe, the accounts and the categories. What
/// they resolved to is stored on the plan, for this run and any that follow. `false`, with nothing
/// written, when the import no longer was queued.
async fn prepare(import: &mut Import, attempt: u32) -> laravel::Result<bool> {
    let started_at = Timestamp::from_second(laravel::now().timestamp().as_second())?;
    let started = import
        .transition([ImportStatus::Queued], ImportStatus::Processing, |update| {
            update.started_at(Some(started_at))
        })
        .await?;
    if !started {
        return Ok(false);
    }
    let plan = import.plan.clone().unwrap_or_else(|| json!({}));
    let entries = |section: &str| plan[section].as_array().cloned().unwrap_or_default();
    let count = |section: &str, action: &str| {
        entries(section)
            .iter()
            .filter(|entry| entry["action"] == action)
            .count()
    };
    log!(
        info,
        import,
        attempt,
        expected_transactions = import.expected_rows(ImportChunkKind::Transactions),
        expected_balances = import.expected_rows(ImportChunkKind::Balances),
        accounts_new = count("accounts", "create"),
        accounts_mapped = count("accounts", "map"),
        categories_new = count("categories", "create"),
        "Full import started"
    );

    // The wipe deletes the user's accounts, so it runs once whatever happens next.
    let wiped = import.stats.as_ref().is_some_and(|stats| stats.get("wiped").is_some());
    if import.mode == ImportMode::Wipe && !wiped {
        import.record_stage(ImportStage::Wipe).await?;
        let wiped = wiper::wipe(import).await?;
        import.record_stats(json!({ "wiped": wiped })).await?;
    }

    import.record_stage(ImportStage::Accounts).await?;
    let account_map = accounts::write(import, &entries("accounts")).await?;

    import.record_stage(ImportStage::Categories).await?;
    let category_ids = categories::write(import, &entries("categories")).await?;

    let mut plan = plan;
    plan["resolved"] = json!({ "accounts": account_map.to_value(), "categories": category_ids });
    import.update().plan(Some(plan)).await?;

    Ok(true)
}

/// `ImportAiScheduler::decide`: what happens to the movements left uncategorized, recorded on the
/// import.
async fn decide_ai(import: &mut Import) -> laravel::Result<ImportAiStatus> {
    let uncategorized = Transaction::query()
        .filter(Transaction::import_id.eq(import.id) & Transaction::category_id.is_null() & Transaction::not_deleted())
        .count()
        .await?;
    let user = User::find_or_fail(import.user_id).await?;
    let status = match uncategorized {
        0 => ImportAiStatus::Skipped,
        _ if !user.is_onboarded() => ImportAiStatus::Onboarding,
        _ if !gate::categorization_allows(&user).await? => ImportAiStatus::Unavailable,
        _ => ImportAiStatus::Queued,
    };

    import
        .record_stats(json!({
            "uncategorized": uncategorized,
            "ai": { "status": status, "total": uncategorized, "processed": 0, "applied": 0 },
        }))
        .await?;

    Ok(status)
}
