//! The importer run by hand, ported from the in-process tests of
//! `tests/Feature/FullImport/FullImportRunTest.php`: the HTTP side runs against Rust there.

use app::enums::{AccountType, ImportStatus};
use app::jobs::ProcessFullImportJob;
use app::models::{Account, Import, ImportChunk, Transaction, User};
use app::services::imports;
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
