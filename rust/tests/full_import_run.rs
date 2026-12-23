//! The importer run by hand, ported from the in-process tests of
//! `tests/Feature/FullImport/FullImportRunTest.php`: the HTTP side runs against Rust there.

use app::enums::{AccountType, CategoryType, ImportAiStatus, ImportStatus};
use app::jobs::ai::{CategorizeImportedTransactionsJob, CategorizeTransactionWithAi};
use app::jobs::{ProcessFullImportJob, UndoImportJob};
use app::models::{Account, AccountBalance, Category, Import, ImportChunk, Transaction, User};
use app::services::forecast::recurring;
use app::services::imports::{self, undoer};
use app::support::php_cache::PhpValues;
use laravel::http::client as http;
use laravel::model::create;
use laravel::queue;
use laravel::testing::prelude::*;
use laravel::time::ToSpan;
use serde_json::{Value, json};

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
    assert!(!imports::run(&mut import, 0).await?);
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

    assert!(imports::run(&mut import, imports::TRANSACTIONS_SECONDS_PER_RUN).await?);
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

    assert!(imports::run(&mut import, imports::TRANSACTIONS_SECONDS_PER_RUN).await?);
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

    imports::run(&mut import, imports::TRANSACTIONS_SECONDS_PER_RUN).await?;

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

    let error = imports::run(&mut import, imports::TRANSACTIONS_SECONDS_PER_RUN)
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
    imports::run(&mut import, imports::TRANSACTIONS_SECONDS_PER_RUN).await?;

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
    imports::run(&mut import, imports::TRANSACTIONS_SECONDS_PER_RUN).await?;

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
    let cache = PhpValues::database()?;
    recurring::kept(&user, space_id).await?;

    assert!(!imports::run(&mut import, 0).await?);
    assert!(cache.list(&key).await?.is_some());

    let import = import.fresh().await?.expect("the import");
    ProcessFullImportJob { import: import.clone() }.dispatch().await?;

    let import = import.fresh().await?.expect("the import");
    assert_eq!(import.status, ImportStatus::Completed);
    assert!(cache.list(&key).await?.is_none());

    Ok(())
}
