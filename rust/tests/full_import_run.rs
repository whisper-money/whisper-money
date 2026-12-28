//! The importer run by hand, ported from the in-process tests of
//! `tests/Feature/FullImport/FullImportRunTest.php`: the HTTP side runs against Rust there.

use std::sync::atomic::{AtomicBool, Ordering};

use app::enums::{AccountType, CategoryType, ImportAiStatus, ImportChunkKind, ImportStatus};
use app::jobs::ai::{CategorizeImportedTransactionsJob, CategorizeTransactionWithAi};
use app::jobs::{ProcessFullImportJob, UndoImportJob};
use app::models::{
    Account, AccountBalance, Budget, BudgetPeriod, BudgetTransaction, Category, Import, ImportChunk, Transaction, User,
};
use app::queue::middleware::{release_unique_lock, unique_lock_key};
use app::services::forecast::recurring;
use app::services::imports::accounts::MAPPED_ACCOUNT_GONE;
use app::services::imports::{self, undoer};
use app::support::cache_store::SerializedValues;
use laravel::http::client as http;
use laravel::model::create;
use laravel::testing::prelude::*;
use laravel::time::ToSpan;
use laravel::time::civil::date;
use laravel::{cache, db, queue};
use serde_json::{Value, json};
use tracing::Level;

use crate::support::fail_queries;
use crate::support::logs::{Logged, Logs};

async fn importer() -> laravel::Result<User> {
    let onboarded_at = Some(laravel::now().timestamp() - (7 * 24).hours());

    create!(User::factory().onboarded() { onboarded_at, currency_code: "EUR" }).await
}

fn plan(accounts: Value, mode: &str) -> Value {
    json!({
        "source": "banktrack",
        "file_name": "banktrack-export.csv",
        "mode": mode,
        "confirm_wipe": mode == "wipe",
        "profile": { "columns": { "date": "Fecha", "amount": "Importe" }, "date_format": "DD-MM-YYYY" },
        "accounts": accounts,
        "categories": [],
    })
}

fn new_account(key: &str, name: &str) -> Value {
    json!({ "key": key, "action": "create", "name": name, "type": "checking", "currency_code": "EUR", "bank_id": null })
}

fn row(account_key: &str, date: &str, amount: i64, description: &str) -> Value {
    json!({ "account_key": account_key, "date": date, "amount": amount, "description": description })
}

/// Stages the plan and its rows through the wizard's endpoints and starts it, without running the
/// job, so a test can run the importer itself.
async fn stage(app: &Application, user: &User, mut plan: Value, rows: Vec<Value>) -> laravel::Result<Import> {
    let queue = queue::fake();
    plan["expected_transactions"] = json!(rows.len());
    plan["expected_balances"] = json!(0);
    let response = app.post("/api/full-imports").acting_as(user).json(plan).await;
    response.assert_created();
    let id = response.json()["id"].as_str().expect("the import id").to_owned();

    for (position, chunk) in rows.chunks(500).enumerate() {
        app.post(format!("/api/full-imports/{id}/chunks"))
            .acting_as(user)
            .json(json!({ "kind": "transactions", "position": position, "rows": chunk }))
            .await
            .assert_ok();
    }
    app.post(format!("/api/full-imports/{id}/start"))
        .acting_as(user)
        .await
        .assert_ok();
    queue.assert_pushed_times::<ProcessFullImportJob>(1);

    Ok(Import::find(id.parse::<laravel::str::Uuid>()?)
        .await?
        .expect("the import"))
}

#[laravel::test]
async fn it_carries_a_large_import_over_several_runs(app: Application) -> laravel::Result<()> {
    let user = importer().await?;
    let rows = (1..=1200)
        .map(|i| row("a0", "2026-09-01", -100 - i, &format!("Row {i}")))
        .collect();
    let mut import = stage(&app, &user, plan(json!([new_account("a0", "Wise")]), "add"), rows).await?;

    // No time to write anything: the accounts are created, the movements wait.
    assert!(!imports::run(&mut import, 0, 1).await?);
    let mut import = import.fresh().await?.expect("the import");
    assert_eq!(import.status, ImportStatus::Processing);
    assert!(
        import
            .plan_at("resolved")
            .is_some_and(|resolved| resolved["accounts"]["targets"].get("a0").is_some())
    );
    let chunks = ImportChunk::query()
        .filter(ImportChunk::import_id.eq(import.id))
        .count()
        .await?;
    assert_eq!(chunks, 3);

    assert!(imports::run(&mut import, imports::TRANSACTIONS_SECONDS_PER_RUN, 1).await?);
    let import = import.fresh().await?.expect("the import");

    // The second run reused the account the first one created.
    assert_eq!(import.status, ImportStatus::Completed);
    assert_eq!(
        Account::query()
            .filter(Account::import_id.eq(import.id))
            .count()
            .await?,
        1
    );
    assert_eq!(
        Transaction::query()
            .filter(Transaction::import_id.eq(import.id))
            .count()
            .await?,
        1200
    );
    let stats = import.stats.expect("the stats");
    assert_eq!(stats["transactions"]["processed"], 1200);
    assert_eq!(stats["transactions"]["imported"], 1200);
    assert_eq!(
        ImportChunk::query()
            .filter(ImportChunk::import_id.eq(import.id))
            .count()
            .await?,
        0
    );

    Ok(())
}

#[laravel::test]
async fn it_does_nothing_for_an_import_that_is_no_longer_queued_or_processing(
    _app: Application,
) -> laravel::Result<()> {
    let mut import = create!(Import::factory() {
        status: ImportStatus::Completed,
        plan: Some(json!({ "accounts": [new_account("a0", "Wise")] })),
    })
    .await?;

    assert!(imports::run(&mut import, imports::TRANSACTIONS_SECONDS_PER_RUN, 1).await?);
    assert!(
        !Account::query()
            .filter(Account::import_id.eq(import.id))
            .exists()
            .await?
    );

    Ok(())
}

#[laravel::test]
async fn it_fails_a_retry_that_finds_the_import_halfway_through_its_preparation(
    app: Application,
) -> laravel::Result<()> {
    let import = create!(Import::factory() {
        status: ImportStatus::Processing,
        plan: Some(json!({ "accounts": [] })),
    })
    .await?;

    app.job(ProcessFullImportJob { import }).await.assert_failed();

    Ok(())
}

#[laravel::test]
async fn it_never_wipes_twice(app: Application) -> laravel::Result<()> {
    let user = importer().await?;
    let mut import = stage(
        &app,
        &user,
        plan(json!([new_account("a0", "Wise")]), "wipe"),
        vec![row("a0", "2026-09-01", -100, "Coffee")],
    )
    .await?;
    import
        .record_stats(json!({ "wiped": { "accounts": 1, "transactions": 3 } }))
        .await?;
    let manual = create!(Account::factory() { user_id: user.id, r#type: AccountType::Checking }).await?;

    imports::run(&mut import, imports::TRANSACTIONS_SECONDS_PER_RUN, 1).await?;

    assert!(Account::find(manual.id).await?.is_some());

    Ok(())
}

#[laravel::test]
async fn it_refuses_at_run_time_a_mapped_account_archived_while_the_import_waited(
    app: Application,
) -> laravel::Result<()> {
    let user = importer().await?;
    let own = create!(Account::factory() { user_id: user.id, r#type: AccountType::Checking }).await?;
    let mut import = stage(
        &app,
        &user,
        plan(
            json!([{ "key": "a0", "action": "map", "target_account_id": own.id }]),
            "add",
        ),
        vec![row("a0", "2026-09-01", -100, "Coffee")],
    )
    .await?;
    Account::query()
        .filter(Account::id.eq(own.id))
        .update()
        .archived_at(Some(laravel::now().timestamp()))
        .await?;

    let error = imports::run(&mut import, imports::TRANSACTIONS_SECONDS_PER_RUN, 1)
        .await
        .expect_err("the archived account");

    assert!(
        error
            .to_string()
            .contains("can no longer receive imported transactions")
    );

    Ok(())
}

#[laravel::test]
async fn it_clears_the_links_of_the_rows_an_import_wrote_when_its_history_row_is_deleted(
    _app: Application,
) -> laravel::Result<()> {
    let user = importer().await?;
    let import = create!(Import::factory() { user_id: user.id }).await?;
    let account = create!(Account::factory() { user_id: user.id, import_id: Some(import.id) }).await?;
    let transaction = create!(Transaction::factory() {
        user_id: user.id,
        account_id: account.id,
        import_id: Some(import.id),
    })
    .await?;
    create!(AccountBalance::factory() { account_id: account.id, import_id: Some(import.id) }).await?;

    import.delete().await?;

    let transaction = Transaction::find(transaction.id).await?.expect("the transaction");
    assert_eq!(transaction.import_id, None);
    assert!(
        !AccountBalance::query()
            .filter(AccountBalance::import_id.is_not_null())
            .exists()
            .await?
    );

    Ok(())
}

/// An import run to the end through the wizard's endpoints.
async fn imported(app: &Application, user: &User) -> laravel::Result<Import> {
    let mut import = stage(
        app,
        user,
        plan(json!([new_account("a0", "Wise")]), "add"),
        vec![row("a0", "2026-09-01", -100, "Coffee")],
    )
    .await?;
    imports::run(&mut import, imports::TRANSACTIONS_SECONDS_PER_RUN, 1).await?;

    Ok(import.fresh().await?.expect("the import"))
}

async fn imported_accounts(import: &Import) -> laravel::Result<bool> {
    Account::query().filter(Account::import_id.eq(import.id)).exists().await
}

#[laravel::test]
async fn it_undoes_on_the_queue_showing_the_import_as_being_undone_meanwhile(app: Application) -> laravel::Result<()> {
    let user = importer().await?;
    let import = imported(&app, &user).await?;
    let queue = queue::fake();
    let undo = format!("/settings/import/{}", import.id);

    app.delete(&undo)
        .acting_as(&user)
        .await
        .assert_session_has("success", json!("The import is being undone."));
    let import = import.fresh().await?.expect("the import");
    assert_eq!(import.status, ImportStatus::Undoing);
    assert!(!import.is_undoable());
    assert!(imported_accounts(&import).await?);
    queue.assert_pushed_times::<UndoImportJob>(1);

    // A second click does not queue it again.
    app.delete(&undo)
        .acting_as(&user)
        .await
        .assert_session_has("errors.default.import", json!(["This import cannot be undone."]));
    queue.assert_pushed_times::<UndoImportJob>(1);

    app.job(UndoImportJob { import: import.clone() })
        .await
        .assert_succeeded();

    let import = import.fresh().await?.expect("the import");
    assert!(import.undone_at.is_some());
    assert_eq!(import.status, ImportStatus::Completed);
    assert!(!imported_accounts(&import).await?);

    Ok(())
}

#[laravel::test]
async fn it_puts_the_import_back_as_it_was_when_the_undo_fails(app: Application) -> laravel::Result<()> {
    let user = importer().await?;
    let import = imported(&app, &user).await?;
    let queue = queue::fake();
    app.delete(format!("/settings/import/{}", import.id))
        .acting_as(&user)
        .await;

    let mut import = import.fresh().await?.expect("the import");
    undoer::give_back(&mut import, "RuntimeException: boom".to_owned()).await?;

    let import = import.fresh().await?.expect("the import");
    assert_eq!(import.status, ImportStatus::Completed);
    assert!(import.is_undoable());
    assert_eq!(import.stats.as_ref().expect("the stats")["undo"]["failed"], true);

    // The worker frees the job's lock when it fails; the fake never ran it.
    release_unique_lock::<UndoImportJob>(import.id).await?;

    // The history says it broke off, without why, and it can be tried again.
    let page = app.get("/settings/import").acting_as(&user).await.assert_inertia();
    page.equals("imports.0.undoable", true)
        .equals("imports.0.undo_failed", true)
        .missing("imports.0.stats.undo.error");
    app.delete(format!("/settings/import/{}", import.id))
        .acting_as(&user)
        .await
        .assert_session_has("success", json!("The import is being undone."));
    queue.assert_pushed_times::<UndoImportJob>(2);

    Ok(())
}

/// The one line logged with this message, which carries what every line about an import does.
fn logged(logs: &Logs, level: Level, message: &str, import: &Import) -> Logged {
    let line = logs
        .at(level)
        .into_iter()
        .find(|line| line.field("message") == Some(message))
        .unwrap_or_else(|| panic!("nothing logged as {message:?}"));
    assert_eq!(line.field("import_id"), Some(import.id.to_string().as_str()));
    assert_eq!(line.field("user_id"), Some(import.user_id.to_string().as_str()));
    assert_eq!(
        line.field("space_id"),
        import.space_id.map(|id| id.to_string()).as_deref()
    );
    assert_eq!(line.field("source"), Some("banktrack"));
    assert_eq!(line.field("mode"), Some("add"));

    line
}

async fn undo_is_locked(import: &Import) -> laravel::Result<bool> {
    let lock = cache::lock(&unique_lock_key::<UndoImportJob>(import.id), 60.seconds())?;
    let free = lock.acquire().await?;
    if free {
        lock.force_release().await?;
    }

    Ok(!free)
}

fn app_with_a_queue() -> Application {
    app::testing::configure()
        .with_env("QUEUE_CONNECTION", "database")
        .create()
}

#[laravel::test(app = app_with_a_queue)]
async fn it_logs_an_undo_when_it_is_requested_and_when_it_is_done(app: Application) -> laravel::Result<()> {
    let user = importer().await?;
    let import = imported(&app, &user).await?;
    let logs = Logs::capture();

    app.delete(format!("/settings/import/{}", import.id))
        .acting_as(&user)
        .await
        .assert_session_has("success", json!("The import is being undone."));

    let requested = logged(&logs, Level::INFO, "Full import undo requested", &import);
    assert_eq!(requested.field("previous_status"), Some("completed"));
    assert!(undo_is_locked(&import).await?);

    app.command("queue:work database --stop-when-empty")
        .await
        .assert_successful();

    let done = logged(&logs, Level::INFO, "Full import undone", &import);
    assert_eq!(done.field("transactions"), Some("1"));
    assert_eq!(done.field("accounts_deleted"), Some("1"));
    assert!(done.field("duration_seconds").is_some());
    assert!(!undo_is_locked(&import).await?);

    Ok(())
}

#[laravel::test(app = app_with_a_queue)]
async fn it_logs_a_failed_undo_and_frees_it_to_be_tried_again(app: Application) -> laravel::Result<()> {
    let user = importer().await?;
    let import = imported(&app, &user).await?;
    app.delete(format!("/settings/import/{}", import.id))
        .acting_as(&user)
        .await;
    // Out of attempts before it runs: the worker fails it.
    db::table("jobs").update(db::values! { attempts: 9 }).await?;
    let logs = Logs::capture();

    app.command("queue:work database --stop-when-empty")
        .await
        .assert_successful();

    let failed = logged(&logs, Level::ERROR, "Full import undo failed", &import);
    assert!(failed.field("attempt").is_some());
    assert_eq!(failed.field("exception"), Some("RuntimeException"));
    // Never the error's own words, which could quote the user's file.
    assert_eq!(
        failed.field("error_message"),
        Some("The import hit an unexpected error.")
    );
    let import = import.fresh().await?.expect("the import");
    assert_eq!(import.status, ImportStatus::Completed);
    assert!(!undo_is_locked(&import).await?);

    Ok(())
}

fn app_with_a_broken_queue() -> Application {
    app::testing::configure()
        .with_env("QUEUE_CONNECTION", "database")
        .with_env("DB_QUEUE_TABLE", "no_such_jobs_table")
        .create()
}

#[laravel::test(app = app_with_a_broken_queue)]
async fn it_puts_the_import_back_when_the_undo_cannot_be_queued(app: Application) -> laravel::Result<()> {
    let user = importer().await?;
    let import = create!(Import::factory() { user_id: user.id, status: ImportStatus::Completed }).await?;

    app.delete(format!("/settings/import/{}", import.id))
        .acting_as(&user)
        .await
        .assert_session_has(
            "errors.default.import",
            json!(["The undo could not be started. Try again."]),
        );

    let import = import.fresh().await?.expect("the import");
    assert_eq!(import.status, ImportStatus::Completed);
    assert!(import.is_undoable());
    assert!(!undo_is_locked(&import).await?);

    Ok(())
}

#[laravel::test]
async fn it_puts_the_import_back_when_what_it_was_cannot_be_recorded(app: Application) -> laravel::Result<()> {
    let user = importer().await?;
    let import = create!(Import::factory() { user_id: user.id, status: ImportStatus::Failed }).await?;
    let queue = queue::fake();
    fail_queries(|sql| sql.starts_with("update `imports` set `stats`"));

    app.delete(format!("/settings/import/{}", import.id))
        .acting_as(&user)
        .await
        .assert_session_has(
            "errors.default.import",
            json!(["The undo could not be started. Try again."]),
        );

    queue.assert_nothing_pushed();
    let import = import.fresh().await?.expect("the import");
    assert_eq!(import.status, ImportStatus::Failed);
    assert!(import.is_undoable());

    Ok(())
}

/// Fails the query that follows the next update of an import that sets the column.
fn fail_the_query_after_setting(column: &'static str) {
    let written = AtomicBool::new(false);
    fail_queries(move |sql| {
        if sql.starts_with("update `imports`") && sql.contains(column) {
            written.store(true, Ordering::Relaxed);
            return false;
        }

        written.swap(false, Ordering::Relaxed)
    });
}

#[laravel::test]
async fn it_does_not_keep_a_claim_for_an_undo_that_broke_off_while_claiming(app: Application) -> laravel::Result<()> {
    let user = importer().await?;
    let import = create!(Import::factory() { user_id: user.id, status: ImportStatus::Failed }).await?;
    let queue = queue::fake();
    fail_the_query_after_setting("`status` = ?");

    app.delete(format!("/settings/import/{}", import.id))
        .acting_as(&user)
        .await
        .assert_status(500);

    queue.assert_nothing_pushed();
    assert_eq!(import.fresh().await?.expect("the import").status, ImportStatus::Failed);

    Ok(())
}

/// A lock an earlier undo could not free: nothing is queued while it is held.
#[laravel::test]
async fn it_puts_the_import_back_when_the_lock_of_its_undo_is_taken(app: Application) -> laravel::Result<()> {
    let user = importer().await?;
    let import = create!(Import::factory() { user_id: user.id, status: ImportStatus::Failed }).await?;
    let queue = queue::fake();
    let lock = cache::lock(&unique_lock_key::<UndoImportJob>(import.id), 60.seconds())?;
    assert!(lock.acquire().await?);

    app.delete(format!("/settings/import/{}", import.id))
        .acting_as(&user)
        .await
        .assert_session_has(
            "errors.default.import",
            json!(["The undo could not be started. Try again."]),
        );

    queue.assert_nothing_pushed();
    assert_eq!(import.fresh().await?.expect("the import").status, ImportStatus::Failed);

    Ok(())
}

/// The sync queue runs the job while it is dispatched: here the undo is done when it breaks off.
#[laravel::test]
async fn it_leaves_an_import_its_job_undid_alone_when_queueing_it_fails(app: Application) -> laravel::Result<()> {
    let user = importer().await?;
    let import = imported(&app, &user).await?;
    fail_the_query_after_setting("`undone_at` = ?");
    let logs = Logs::capture();

    app.delete(format!("/settings/import/{}", import.id))
        .acting_as(&user)
        .await
        .assert_session_has("success", json!("The import is being undone."));

    line(&logs, "The full import undo could not be queued");
    let undone = import.fresh().await?.expect("the import");
    assert_eq!(undone.status, ImportStatus::Completed);
    assert!(undone.undone_at.is_some());

    Ok(())
}

#[laravel::test(app = app_with_a_broken_queue)]
async fn it_goes_back_to_a_draft_when_the_import_cannot_be_queued(app: Application) -> laravel::Result<()> {
    let user = importer().await?;
    let mut plan = plan(json!([new_account("a0", "Wise")]), "add");
    plan["expected_transactions"] = json!(1);
    plan["expected_balances"] = json!(0);
    let created = app.post("/api/full-imports").acting_as(&user).json(plan).await;
    created.assert_created();
    let id = created.json()["id"].as_str().expect("the import id").to_owned();
    app.post(format!("/api/full-imports/{id}/chunks"))
        .acting_as(&user)
        .json(json!({ "kind": "transactions", "position": 0, "rows": [row("a0", "2026-09-01", -100, "Coffee")] }))
        .await
        .assert_ok();

    // The second start gets as far as the first: the import isn't taken for one already running.
    for _ in 0..2 {
        app.post(format!("/api/full-imports/{id}/start"))
            .acting_as(&user)
            .await
            .assert_status(503)
            .assert_json_path("message", json!("The import could not be sent. Try again."));

        let import = Import::find(id.parse::<laravel::str::Uuid>()?)
            .await?
            .expect("the import");
        assert_eq!(import.status, ImportStatus::Draft);
        assert_eq!(import.stats.as_ref().expect("the stats")["stage"], "upload");
        assert!(import.plan.is_some());
        assert_eq!(import.chunks().count().await?, 1);
    }

    Ok(())
}

/// `FullImportAiTest.php`: an import of one categorized and two uncategorized movements, run to the
/// end with the queue faked, so its AI pass is queued and not run.
async fn imported_for_ai(app: &Application, user: &User) -> laravel::Result<(Import, queue::QueueFake)> {
    let groceries = create!(Category::factory() { user_id: user.id, r#type: CategoryType::Expense }).await?;
    let mut plan = plan(json!([new_account("a0", "Wise")]), "add");
    plan["categories"] = json!([{ "key": "c0", "action": "match", "category_id": groceries.id }]);
    let mut categorized = row("a0", "2026-09-01", -100, "Mercadona");
    categorized["category_key"] = json!("c0");
    let mut import = stage(
        app,
        user,
        plan,
        vec![
            categorized,
            row("a0", "2026-09-02", -200, "Uber trip"),
            row("a0", "2026-09-03", -300, "Netflix"),
        ],
    )
    .await?;

    let queue = queue::fake();
    imports::run(&mut import, imports::TRANSACTIONS_SECONDS_PER_RUN, 1).await?;

    Ok((import.fresh().await?.expect("the import"), queue))
}

fn ai_status(import: &Import) -> Value {
    import.stats.clone().unwrap_or_default()["ai"]["status"].clone()
}

#[laravel::test]
async fn it_never_queues_the_per_transaction_ai_call_for_imported_rows_and_queues_one_batch_instead(
    app: Application,
) -> laravel::Result<()> {
    let user = importer().await?;
    user.record_ai_consent().await?;

    let (import, queue) = imported_for_ai(&app, &user).await?;

    queue.assert_not_pushed::<CategorizeTransactionWithAi>();
    queue.assert_pushed_times::<CategorizeImportedTransactionsJob>(1);
    queue.assert_pushed_where::<CategorizeImportedTransactionsJob>(|job| job.import.id == import.id);
    assert_eq!(import.stats.clone().unwrap_or_default()["uncategorized"], 2);
    assert_eq!(ai_status(&import), json!(ImportAiStatus::Queued));

    Ok(())
}

#[laravel::test]
async fn it_queues_no_batch_when_the_ai_gate_is_closed(app: Application) -> laravel::Result<()> {
    let user = importer().await?;

    let (import, queue) = imported_for_ai(&app, &user).await?;

    queue.assert_not_pushed::<CategorizeImportedTransactionsJob>();
    assert_eq!(ai_status(&import), json!(ImportAiStatus::Unavailable));

    Ok(())
}

#[laravel::test]
async fn it_leaves_a_user_still_onboarding_to_the_onboarding_ai_step(app: Application) -> laravel::Result<()> {
    let user = create!(User::factory() { onboarded_at: None, currency_code: "EUR" }).await?;
    user.record_ai_consent().await?;

    let (import, queue) = imported_for_ai(&app, &user).await?;

    queue.assert_not_pushed::<CategorizeImportedTransactionsJob>();
    assert_eq!(ai_status(&import), json!(ImportAiStatus::Onboarding));

    Ok(())
}

#[laravel::test]
async fn it_does_nothing_when_the_gate_closed_while_the_batch_waited(app: Application) -> laravel::Result<()> {
    let user = importer().await?;
    user.record_ai_consent().await?;
    let (import, queue) = imported_for_ai(&app, &user).await?;
    drop(queue);
    user.revoke_ai_consent().await?;
    let http = http::fake();

    CategorizeImportedTransactionsJob { import: import.clone() }
        .dispatch()
        .await?;

    http.assert_nothing_sent();
    let import = import.fresh().await?.expect("the import");
    assert_eq!(ai_status(&import), json!(ImportAiStatus::Unavailable));
    assert_eq!(
        Transaction::query()
            .filter(Transaction::import_id.eq(import.id) & Transaction::category_id.is_null())
            .count()
            .await?,
        2
    );

    Ok(())
}

#[laravel::test]
async fn it_forgets_the_recurring_charges_kept_for_the_space_once_the_import_has_finished_not_before(
    app: Application,
) -> laravel::Result<()> {
    let user = importer().await?;
    let rows = vec![row("a0", "2026-09-01", -100, "Row")];
    let mut import = stage(&app, &user, plan(json!([new_account("a0", "Wise")]), "add"), rows).await?;
    let user = User::find(user.id).await?.expect("the user");
    let space_id = import.space_id.expect("the import's space");
    let key = format!("forecast:recurring-charges:v2:{}:{space_id}", user.id);
    let cache = SerializedValues::database()?;
    recurring::kept(&user, space_id).await?;

    assert!(!imports::run(&mut import, 0, 1).await?);
    assert!(cache.list(&key).await?.is_some());

    let import = import.fresh().await?.expect("the import");
    ProcessFullImportJob { import: import.clone() }.dispatch().await?;

    let import = import.fresh().await?.expect("the import");
    assert_eq!(import.status, ImportStatus::Completed);
    assert!(cache.list(&key).await?.is_none());

    Ok(())
}

/// The one line logged with this message, at any level.
fn line(logs: &Logs, message: &str) -> Logged {
    let mut lines: Vec<_> = [Level::ERROR, Level::WARN, Level::INFO]
        .into_iter()
        .flat_map(|level| logs.at(level))
        .filter(|line| line.field("message") == Some(message))
        .collect();
    assert_eq!(lines.len(), 1, "lines logged as {message:?}");

    lines.remove(0)
}

fn assert_fields(line: &Logged, fields: &[(&str, &str)]) {
    for (name, value) in fields {
        assert_eq!(line.field(name), Some(*value), "{name}");
    }
}

#[laravel::test]
async fn it_logs_the_start_and_the_end_of_an_import_with_ids_and_counts_only(app: Application) -> laravel::Result<()> {
    let user = importer().await?;
    let mut account = new_account("a0", "Wise Personal");
    account["new_bank_name"] = json!("Private Bank Name");
    let mut coffee = row("a0", "2026-09-01", -100, "Coffee at Secret Place");
    coffee["notes"] = json!("private note");
    let logs = Logs::capture();

    let import = stage(&app, &user, plan(json!([account]), "add"), vec![coffee]).await?;
    ProcessFullImportJob { import: import.clone() }.dispatch().await?;

    let started = logged(&logs, Level::INFO, "Full import started", &import);
    assert_fields(
        &started,
        &[
            ("attempt", "1"),
            ("expected_transactions", "1"),
            ("expected_balances", "0"),
            ("accounts_new", "1"),
            ("accounts_mapped", "0"),
            ("categories_new", "0"),
        ],
    );
    let finished = logged(&logs, Level::INFO, "Full import finished", &import);
    assert_fields(
        &finished,
        &[
            ("status", "completed"),
            ("imported", "1"),
            ("skipped_duplicates", "0"),
            ("banks_created", "1"),
            ("balances_imported", "0"),
            ("ai_status", "unavailable"),
        ],
    );
    assert!(finished.field("duration_seconds").is_some());

    // Nothing from the file reaches the logs: names, descriptions, notes, the file name.
    for level in [Level::ERROR, Level::WARN, Level::INFO] {
        let logged = format!("{:?}", logs.at(level));
        for private in [
            "Wise Personal",
            "Private Bank Name",
            "Secret Place",
            "private note",
            "banktrack-export.csv",
        ] {
            assert!(!logged.contains(private), "{private}: {logged}");
        }
    }

    Ok(())
}

/// An import that `failed` closes, halfway through its movements.
async fn halfway(user: &User) -> laravel::Result<Import> {
    let import = create!(Import::factory() {
        user_id: user.id,
        status: ImportStatus::Processing,
        plan: Some(json!({ "accounts": [] })),
        stats: Some(json!({ "stage": "transactions" })),
    })
    .await?;
    create!(ImportChunk {
        import_id: import.id,
        kind: ImportChunkKind::Transactions,
        position: 0_u32,
        row_count: 0_u32,
        rows: json!([]),
    })
    .await?;

    Ok(import)
}

#[laravel::test(app = app_with_a_queue)]
async fn it_logs_the_failure_keeps_the_real_reason_and_shows_the_user_a_friendly_one(
    app: Application,
) -> laravel::Result<()> {
    let user = importer().await?;
    let import = halfway(&user).await?;
    ProcessFullImportJob { import: import.clone() }.dispatch().await?;
    let logs = Logs::capture();

    app.command("queue:work database --stop-when-empty")
        .await
        .assert_successful();

    let failed = line(&logs, "Full import failed");
    assert_eq!(failed.level, Level::ERROR);
    assert_fields(
        &failed,
        &[
            ("import_id", &import.id.to_string()),
            ("attempt", "1"),
            ("stage", "transactions"),
            ("exception", "RuntimeException"),
            ("error_message", imports::HALF_PREPARED),
        ],
    );
    // The totals of an import that wrote nothing are zeros, as PHP logs them.
    assert_fields(
        &line(&logs, "Full import finished"),
        &[("status", "failed"), ("imported", "0")],
    );

    let import = import.fresh().await?.expect("the import");
    assert_eq!(import.status, ImportStatus::Failed);
    assert_eq!(
        import.error,
        Some(format!("RuntimeException: {}", imports::HALF_PREPARED))
    );
    // What it wrote stays undoable; the staged file doesn't stay.
    assert!(import.is_undoable());
    assert_eq!(import.plan, None);
    assert_eq!(import.chunks().count().await?, 0);

    app.get(format!("/api/full-imports/{}", import.id))
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_json_path("error", json!("The import stopped before it finished."))
        .assert_dont_see(imports::HALF_PREPARED);

    Ok(())
}

/// The job can fail after the import it ran moved on: queueing the AI pass failed once the import
/// was complete, and the user undid it before the retries ran out.
#[laravel::test(app = app_with_a_queue)]
async fn it_leaves_an_import_that_is_no_longer_running_alone_when_its_job_fails_late(
    app: Application,
) -> laravel::Result<()> {
    let user = importer().await?;
    for (status, undone_at) in [
        (ImportStatus::Undoing, None),
        (ImportStatus::Failed, Some(laravel::now().timestamp())),
        (ImportStatus::Draft, None),
    ] {
        let mut import = halfway(&user).await?;
        import.update().status(status).undone_at(undone_at).await?;
        ProcessFullImportJob { import: import.clone() }.dispatch().await?;
        // Out of attempts before it runs: the worker fails it.
        db::table("jobs").update(db::values! { attempts: 9 }).await?;

        work_the_queue(&app).await;

        assert_eq!(db::table("jobs").count().await?, 0);
        let import = import.fresh().await?.expect("the import");
        assert_eq!(import.status, status);
        assert_eq!(import.error, None);
        assert!(import.plan.is_some());
        assert_eq!(import.chunks().count().await?, 1);
    }

    Ok(())
}

#[laravel::test]
async fn it_neither_starts_nor_closes_an_import_that_moved_on_since_it_was_read(
    _app: Application,
) -> laravel::Result<()> {
    let user = importer().await?;
    let import = halfway(&user).await?;
    let mut queued = import.clone();
    queued.status = ImportStatus::Queued;
    queued.plan = Some(json!({ "accounts": [new_account("a0", "Wise")] }));
    let mut processing = import.clone();
    let mut undoing = import.clone();
    undoing.status = ImportStatus::Undoing;
    Import::query()
        .filter(Import::id.eq(import.id))
        .update()
        .status(ImportStatus::Failed)
        .await?;

    assert!(imports::run(&mut queued, imports::TRANSACTIONS_SECONDS_PER_RUN, 1).await?);
    assert!(!imports::finish(&mut processing, ImportStatus::Completed, None).await?);
    undoer::give_back(&mut undoing, "RuntimeException: boom".to_owned()).await?;

    let import = import.fresh().await?.expect("the import");
    assert_eq!(import.status, ImportStatus::Failed);
    assert!(import.plan.is_some());
    assert_eq!(import.stats, Some(json!({ "stage": "transactions" })));
    assert_eq!(import.chunks().count().await?, 1);
    assert!(!imported_accounts(&import).await?);

    Ok(())
}

#[laravel::test]
async fn it_logs_what_a_wipe_deleted(app: Application) -> laravel::Result<()> {
    let user = importer().await?;
    create!(Account::factory() { user_id: user.id, r#type: AccountType::Checking, name: "Very Private Account" })
        .await?;
    let mut import = stage(
        &app,
        &user,
        plan(json!([new_account("a0", "Wise")]), "wipe"),
        vec![row("a0", "2026-09-01", -100, "Coffee")],
    )
    .await?;
    let logs = Logs::capture();

    imports::run(&mut import, imports::TRANSACTIONS_SECONDS_PER_RUN, 1).await?;

    let wiped = line(&logs, "Full import wiped the manual accounts");
    assert_eq!(wiped.level, Level::INFO);
    assert_fields(&wiped, &[("mode", "wipe"), ("accounts", "1"), ("transactions", "0")]);
    assert!(!format!("{wiped:?}").contains("Very Private Account"));

    Ok(())
}

/// An import past its preparation, with one movement staged: `extra` over a valid one.
async fn prepared(app: &Application, user: &User, extra: Value) -> laravel::Result<Import> {
    let mut import = stage(
        app,
        user,
        plan(json!([new_account("a0", "Wise")]), "add"),
        vec![row("a0", "2026-09-01", -100, "Coffee")],
    )
    .await?;
    assert!(!imports::run(&mut import, 0, 1).await?);
    let mut staged = row("a0", "2026-09-01", -100, "Coffee");
    for (key, value) in extra.as_object().expect("the fields") {
        staged[key] = value.clone();
    }
    ImportChunk::query()
        .filter(ImportChunk::import_id.eq(import.id))
        .update()
        .rows(json!([staged]))
        .await?;

    Ok(import.fresh().await?.expect("the import"))
}

async fn work_the_queue(app: &Application) {
    app.command("queue:work database --stop-when-empty")
        .await
        .assert_successful();
}

#[laravel::test(app = app_with_a_queue)]
async fn it_leaves_an_error_after_the_preparation_to_the_worker_and_its_retries(
    app: Application,
) -> laravel::Result<()> {
    let user = importer().await?;
    let import = prepared(&app, &user, json!({ "date": "not-a-date" })).await?;
    ProcessFullImportJob { import: import.clone() }.dispatch().await?;
    let logs = Logs::capture();

    work_the_queue(&app).await;

    // Back on the queue, and reported by the worker.
    assert_eq!(
        import.fresh().await?.expect("the import").status,
        ImportStatus::Processing
    );
    assert_eq!(db::table("jobs").count().await?, 1);
    assert_eq!(logs.reported().len(), 1);

    for _ in 0..2 {
        app.travel(5.minutes());
        work_the_queue(&app).await;
    }

    // Out of attempts: each one reported, and the import closed without a report of its own.
    assert_eq!(import.fresh().await?.expect("the import").status, ImportStatus::Failed);
    assert_eq!(db::table("jobs").count().await?, 0);
    assert_fields(&line(&logs, "Full import failed"), &[("attempt", "3")]);
    assert_eq!(logs.reported().len(), 4);

    // One the job fails by hand never reaches the worker as an error, and is reported all the same.
    ProcessFullImportJob {
        import: halfway(&user).await?,
    }
    .dispatch()
    .await?;
    work_the_queue(&app).await;
    assert_eq!(logs.reported().len(), 6);

    Ok(())
}

#[laravel::test(app = app_with_a_queue)]
async fn it_fails_right_away_with_the_real_cause_when_an_attempt_dies_while_preparing(
    app: Application,
) -> laravel::Result<()> {
    let user = importer().await?;
    let gone = create!(Account::factory() {
        user_id: user.id, r#type: AccountType::Checking, archived_at: Some(laravel::now().timestamp()),
    })
    .await?;
    let import = create!(Import::factory() {
        user_id: user.id,
        status: ImportStatus::Queued,
        plan: Some(json!({ "accounts": [{ "key": "a0", "action": "map", "target_account_id": gone.id }] })),
    })
    .await?;
    ProcessFullImportJob { import: import.clone() }.dispatch().await?;
    let logs = Logs::capture();

    work_the_queue(&app).await;

    // Failed on its first attempt, with the cause reported once.
    assert_eq!(db::table("jobs").count().await?, 0);
    assert_fields(
        &line(&logs, "Full import failed"),
        &[("attempt", "1"), ("error_message", MAPPED_ACCOUNT_GONE)],
    );
    assert_eq!(logs.reported().len(), 2);
    let import = import.fresh().await?.expect("the import");
    assert_eq!(import.status, ImportStatus::Failed);
    assert_eq!(import.error, Some(format!("RuntimeException: {MAPPED_ACCOUNT_GONE}")));

    Ok(())
}

#[laravel::test(app = app_with_a_queue)]
async fn it_keeps_the_sql_and_its_bound_values_of_a_database_error_out_of_the_logs_and_the_import_row(
    app: Application,
) -> laravel::Result<()> {
    let user = importer().await?;
    // Too long for its column: the server refuses the row.
    let private = json!({
        "description": "Pharmacy near Secret Street 12",
        "notes": "Private note",
        "currency_code": "NOT-A-CURRENCY",
        "amount": -4250,
    });
    let import = prepared(&app, &user, private).await?;
    ProcessFullImportJob { import: import.clone() }.dispatch().await?;
    db::table("jobs").update(db::values! { attempts: 2 }).await?;
    let logs = Logs::capture();

    work_the_queue(&app).await;

    let failed = line(&logs, "Full import failed");
    assert_fields(
        &failed,
        &[
            ("exception", "Illuminate\\Database\\QueryException"),
            ("error_message", "SQLSTATE[22001] (1406)"),
        ],
    );
    let stored = import.fresh().await?.expect("the import").error.expect("the reason");
    assert_eq!(stored, "Illuminate\\Database\\QueryException: SQLSTATE[22001] (1406)");
    let failed = format!("{failed:?}");
    for private in ["Secret Street", "Private note", "-4250", "insert into", "Data too long"] {
        assert!(!failed.contains(private), "{private}: {failed}");
    }

    Ok(())
}

#[laravel::test]
async fn it_queues_the_next_run_when_one_stops_at_its_deadline(app: Application) -> laravel::Result<()> {
    let user = importer().await?;
    let import = prepared(&app, &user, json!({})).await?;
    create!(ImportChunk {
        import_id: import.id,
        kind: ImportChunkKind::Transactions,
        position: 1_u32,
        row_count: 1_u32,
        rows: json!([row("a0", "2026-09-02", -200, "Lunch")]),
    })
    .await?;
    let user = User::find(user.id).await?.expect("the user");
    let space_id = import.space_id.expect("the import's space");
    recurring::kept(&user, space_id).await?;
    let queue = queue::fake();
    let logs = Logs::capture();
    // Writing the first chunk takes longer than a run may.
    let clock = app.clone();
    db::listen(move |query| {
        if query.sql.starts_with("delete from `import_chunks`") {
            clock.travel(5.minutes());
        }
    });

    app.job(ProcessFullImportJob { import: import.clone() })
        .await
        .assert_succeeded();

    let resumed = logged(&logs, Level::WARN, "Full import resumed", &import);
    assert_fields(&resumed, &[("attempt", "1"), ("processed", "1")]);
    let next = queue.pushed::<ProcessFullImportJob>();
    assert_eq!(next.len(), 1);
    assert_eq!(next[0].job().import.id, import.id);
    let key = format!("forecast:recurring-charges:v2:{}:{space_id}", user.id);
    assert!(SerializedValues::database()?.list(&key).await?.is_some());

    Ok(())
}

#[laravel::test]
async fn it_merges_stats_written_from_a_stale_copy_instead_of_overwriting_them(
    _app: Application,
) -> laravel::Result<()> {
    let mut import = create!(Import::factory() { stats: Some(json!({ "stage": "ai" })) }).await?;
    let mut stale = import.fresh().await?.expect("the import");

    import
        .record_stats(json!({ "ai": { "status": "running", "processed": 5 } }))
        .await?;
    stale.record_stats(json!({ "stage": "done" })).await?;

    assert_eq!(
        import.fresh().await?.expect("the import").stats,
        Some(json!({ "stage": "done", "ai": { "status": "running", "processed": 5 } }))
    );

    Ok(())
}

#[laravel::test]
async fn it_puts_imported_rows_into_the_budget_that_tracks_their_category(app: Application) -> laravel::Result<()> {
    let user = importer().await?;
    let groceries = create!(Category::factory() { user_id: user.id, r#type: CategoryType::Expense }).await?;
    let budget = create!(Budget::factory() { user_id: user.id }).await?;
    budget.categories().attach(groceries.id).await?;
    let period = create!(BudgetPeriod::factory() {
        budget_id: budget.id, start_date: date(2026, 9, 1), end_date: date(2026, 9, 30),
    })
    .await?;
    let mut plan = plan(json!([new_account("a0", "Wise")]), "add");
    plan["categories"] = json!([{ "key": "c0", "action": "match", "category_id": groceries.id }]);
    let mut shopping = row("a0", "2026-09-10", -4250, "Mercadona");
    shopping["category_key"] = json!("c0");
    let mut import = stage(&app, &user, plan, vec![shopping]).await?;

    imports::run(&mut import, imports::TRANSACTIONS_SECONDS_PER_RUN, 1).await?;

    let tracked = BudgetTransaction::query().filter(BudgetTransaction::budget_period_id.eq(period.id));
    assert_eq!(tracked.count().await?, 1);

    Ok(())
}

/// How many queued jobs have this in their name.
async fn queued(name: &str) -> laravel::Result<usize> {
    let payloads: Vec<String> = db::table("jobs").pluck("payload").await?;

    Ok(payloads.iter().filter(|payload| payload.contains(name)).count())
}

#[laravel::test(app = app_with_a_queue)]
async fn it_assigns_imported_rows_to_budgets_in_one_batch_per_chunk_without_budget_emails(
    app: Application,
) -> laravel::Result<()> {
    let user = importer().await?;
    let rows = (1..=501)
        .map(|i| row("a0", "2026-09-01", -100, &format!("Row {i}")))
        .collect();
    let mut import = stage(&app, &user, plan(json!([new_account("a0", "Wise")]), "add"), rows).await?;

    imports::run(&mut import, imports::TRANSACTIONS_SECONDS_PER_RUN, 1).await?;

    assert_eq!(queued("ReassignTransactionsToBudgets").await?, 2);
    assert_eq!(queued("\"notify\":false").await?, 2);
    assert_eq!(queued("AssignTransactionToBudget").await?, 0);
    assert_eq!(queued("reassign_updated_transaction_to_budget").await?, 0);

    // A later edit of an imported row goes through the per-row listener again.
    let edited = Transaction::query()
        .filter(Transaction::import_id.eq(import.id))
        .first()
        .await?
        .expect("an imported row");
    app.patch(format!("/transactions/{}", edited.id))
        .acting_as(&user)
        .json(json!({ "notes": "Edited" }))
        .await
        .assert_ok();
    assert_eq!(queued("reassign_updated_transaction_to_budget").await?, 1);

    Ok(())
}

#[laravel::test]
async fn it_keeps_a_draft_that_is_still_receiving_chunks_out_of_the_prune(app: Application) -> laravel::Result<()> {
    let user = importer().await?;
    let mut plan = plan(json!([new_account("a0", "Wise")]), "add");
    plan["expected_transactions"] = json!(1);
    plan["expected_balances"] = json!(0);
    let created = app.post("/api/full-imports").acting_as(&user).json(plan).await;
    let id = created.json()["id"].as_str().expect("the import id").to_owned();

    app.travel((2 * 24).hours());
    app.post(format!("/api/full-imports/{id}/chunks"))
        .acting_as(&user)
        .json(json!({ "kind": "transactions", "position": 0, "rows": [row("a0", "2026-09-01", -100, "Coffee")] }))
        .await
        .assert_ok();
    app.command(r"model:prune --model='App\Models\Import'")
        .await
        .assert_successful();

    assert!(Import::find(id.parse::<laravel::str::Uuid>()?).await?.is_some());

    Ok(())
}
