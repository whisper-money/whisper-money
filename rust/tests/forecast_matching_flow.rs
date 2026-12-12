//! The forecast listeners and the bulk job, as transactions are booked, edited, deleted and
//! imported, ported from `tests/Feature/Forecast/ForecastMatchingFlowTest.php`. The queue runs in
//! line in tests, so a booked transaction is matched by the time its event is dispatched. Rust has
//! no model hook after a write, so each test dispatches the event the write would.

use app::enums::AccountType;
use app::events::{TransactionCreated, TransactionDeleted, TransactionUpdated};
use app::jobs::{MatchTransactionToForecast, MatchTransactionsToForecast};
use app::models::{Account, ForecastItem, ForecastMatch, Transaction, User};
use laravel::db::{self, col};
use laravel::model::{create, update};
use laravel::queue;
use laravel::testing::prelude::*;
use laravel::time::civil::Date;
use serde_json::{Value, json};

fn day(text: &str) -> Date {
    text.parse().expect("a Y-m-d date")
}

struct World {
    user: User,
    checking: Account,
    rent: ForecastItem,
}

/// `beforeEach()`: a user with a checking account and a rent line.
async fn world() -> laravel::Result<World> {
    let user = create!(User::factory() {}).await?;
    let checking = checking_of(&user).await?;
    let rent = create!(ForecastItem::factory().amount(-90_000) {
        user_id: user.id,
        account_id: checking.id,
        anchor_date: day("2026-01-01"),
        date_window_days: 3_u16,
        amount_tolerance: 500,
        match_rules_json: Some(json!({ "in": ["alquiler", { "var": "description" }] })),
    })
    .await?;

    Ok(World { user, checking, rent })
}

async fn checking_of(user: &User) -> laravel::Result<Account> {
    create!(Account::factory() { user_id: user.id, r#type: AccountType::Checking, currency_code: "EUR" }).await
}

/// `forecastCharge()`.
async fn charge(account: &Account, on: &str, amount: i64, description: &str) -> laravel::Result<Transaction> {
    create!(Transaction::factory() {
        user_id: account.user_id,
        account_id: account.id,
        description: description,
        transaction_date: day(on),
        amount,
        currency_code: &account.currency_code,
    })
    .await
}

/// A charge as the app books it: the row, then `TransactionCreated`.
async fn book(account: &Account, on: &str, amount: i64, description: &str) -> laravel::Result<Transaction> {
    let transaction = charge(account, on, amount, description).await?;
    TransactionCreated {
        transaction: transaction.clone(),
    }
    .dispatch()
    .await?;

    Ok(transaction)
}

async fn edited(transaction: &Transaction, changed: &[&str]) -> laravel::Result<()> {
    TransactionUpdated {
        transaction: transaction.clone(),
        changed: changed.iter().map(|column| (*column).to_owned()).collect(),
    }
    .dispatch()
    .await
}

async fn deleted(transaction: &Transaction) -> laravel::Result<()> {
    Transaction::query()
        .filter(Transaction::id.eq(transaction.id))
        .update()
        .deleted_at(laravel::now().timestamp())
        .await?;
    TransactionDeleted {
        transaction: transaction.clone(),
    }
    .dispatch()
    .await
}

async fn matches() -> laravel::Result<u64> {
    ForecastMatch::query().count().await
}

async fn match_of(transaction: &Transaction) -> laravel::Result<Option<ForecastMatch>> {
    ForecastMatch::query()
        .filter(ForecastMatch::transaction_id.eq(transaction.id))
        .first()
        .await
}

/// `Queue::fake([MatchTransactionsToForecast::class, CallQueuedListener::class])`.
fn fake_forecast_queue() -> queue::QueueFake {
    queue::fake()
        .only::<MatchTransactionsToForecast>()
        .only::<MatchTransactionToForecast>()
}

async fn activate(user: &User) -> laravel::Result<()> {
    user.features().activate(app::features::forecast).await
}

// ---------------------------------------------------------------------------------------------
// with the Forecast flag on
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn with_the_forecast_flag_on_it_matches_a_transaction_when_it_is_booked(
    _app: Application,
) -> laravel::Result<()> {
    let world = world().await?;
    activate(&world.user).await?;

    let payment = book(&world.checking, "2026-11-01", -90_000, "ALQUILER NOVIEMBRE").await?;

    let found = match_of(&payment).await?.expect("a match");
    assert_eq!(found.forecast_item_id, world.rent.id);

    Ok(())
}

#[laravel::test]
async fn with_the_forecast_flag_on_it_matches_again_when_an_edit_changes_what_the_match_reads(
    _app: Application,
) -> laravel::Result<()> {
    let world = world().await?;
    activate(&world.user).await?;
    let mut payment = book(&world.checking, "2026-11-01", -90_000, "BIZUM").await?;
    assert_eq!(matches().await?, 0);

    update!(payment {
        description: "ALQUILER NOVIEMBRE"
    })
    .await?;
    edited(&payment, &["description"]).await?;
    assert!(match_of(&payment).await?.is_some());

    update!(payment { amount: -120_000_i64 }).await?;
    edited(&payment, &["amount"]).await?;
    assert_eq!(matches().await?, 0);

    Ok(())
}

#[laravel::test]
async fn with_the_forecast_flag_on_it_queues_nothing_for_an_edit_outside_what_a_match_reads(
    _app: Application,
) -> laravel::Result<()> {
    let world = world().await?;
    activate(&world.user).await?;
    let payment = book(&world.checking, "2026-11-01", -90_000, "ALQUILER NOVIEMBRE").await?;
    let queue = queue::fake();

    edited(&payment, &["external_transaction_id", "updated_at"]).await?;

    queue.assert_not_pushed::<MatchTransactionToForecast>();

    Ok(())
}

#[laravel::test]
async fn with_the_forecast_flag_on_it_drops_the_match_when_the_transaction_is_deleted(
    _app: Application,
) -> laravel::Result<()> {
    let world = world().await?;
    activate(&world.user).await?;
    let payment = book(&world.checking, "2026-11-01", -90_000, "ALQUILER NOVIEMBRE").await?;
    assert_eq!(matches().await?, 1);

    deleted(&payment).await?;

    assert_eq!(matches().await?, 0);

    Ok(())
}

#[laravel::test]
async fn with_the_forecast_flag_on_it_queues_nothing_for_a_user_without_forecast_lines(
    _app: Application,
) -> laravel::Result<()> {
    let _world = world().await?;
    let other = create!(User::factory() {}).await?;
    activate(&other).await?;
    let account = checking_of(&other).await?;
    let queue = queue::fake();

    book(&account, "2026-11-01", -90_000, "ALQUILER").await?;

    queue.assert_not_pushed::<MatchTransactionToForecast>();

    Ok(())
}

#[laravel::test]
async fn with_the_forecast_flag_on_it_matches_a_batch_leaving_what_already_has_a_match_alone(
    _app: Application,
) -> laravel::Result<()> {
    let world = world().await?;
    activate(&world.user).await?;
    let matched = book(&world.checking, "2026-11-01", -90_000, "ALQUILER NOVIEMBRE").await?;
    let original = match_of(&matched).await?.expect("a match").id;
    let unmatched = charge(&world.checking, "2026-12-01", -90_000, "ALQUILER DICIEMBRE").await?;

    for _ in 0..2 {
        app::jobs::MatchTransactionsToForecast {
            transaction_ids: vec![matched.id, unmatched.id],
        }
        .dispatch()
        .await?;
    }

    assert_eq!(match_of(&matched).await?.expect("a match").id, original);
    assert_eq!(
        match_of(&unmatched)
            .await?
            .expect("a match")
            .occurrence_date
            .to_string(),
        "2026-12-01"
    );
    assert_eq!(matches().await?, 2);

    Ok(())
}

fn import_plan(account: &Account) -> Value {
    json!({
        "source": "banktrack",
        "file_name": "banktrack-export.csv",
        "mode": "add",
        "confirm_wipe": false,
        "profile": { "columns": { "date": "Fecha", "amount": "Importe" }, "date_format": "DD-MM-YYYY" },
        "accounts": [{ "key": "a0", "action": "map", "target_account_id": account.id }],
        "categories": [],
    })
}

fn import_row(date: &str, amount: i64, description: &str) -> Value {
    json!({ "account_key": "a0", "date": date, "amount": amount, "description": description })
}

/// `FullImportFixtures::run()`: stages the plan and its rows through the wizard's endpoints and
/// starts it. Whatever the test left unfaked runs in line.
async fn run_import(app: &Application, user: &User, account: &Account, rows: Vec<Value>) -> laravel::Result<()> {
    let mut plan = import_plan(account);
    plan["expected_transactions"] = json!(rows.len());
    plan["expected_balances"] = json!(0);
    let response = app.post("/api/full-imports").acting_as(user).json(plan).await;
    response.assert_created();
    let id = response.json()["id"].as_str().expect("the import id").to_owned();

    app.post(format!("/api/full-imports/{id}/chunks"))
        .acting_as(user)
        .json(json!({ "kind": "transactions", "position": 0, "rows": rows }))
        .await
        .assert_ok();
    app.post(format!("/api/full-imports/{id}/start"))
        .acting_as(user)
        .await
        .assert_ok();

    Ok(())
}

async fn onboarded_world() -> laravel::Result<World> {
    let user = create!(User::factory().onboarded() { currency_code: "EUR" }).await?;
    let checking = checking_of(&user).await?;
    let rent = create!(ForecastItem::factory().amount(-90_000) {
        user_id: user.id,
        account_id: checking.id,
        anchor_date: day("2026-01-01"),
        date_window_days: 3_u16,
        amount_tolerance: 500,
        match_rules_json: Some(json!({ "in": ["alquiler", { "var": "description" }] })),
    })
    .await?;

    Ok(World { user, checking, rent })
}

#[laravel::test]
async fn with_the_forecast_flag_on_it_matches_the_rows_a_full_import_writes_in_one_job_per_chunk_not_per_row(
    app: Application,
) -> laravel::Result<()> {
    let world = onboarded_world().await?;
    activate(&world.user).await?;
    let queue = fake_forecast_queue();

    run_import(
        &app,
        &world.user,
        &world.checking,
        vec![
            import_row("2026-11-01", -90_000, "ALQUILER NOVIEMBRE"),
            import_row("2026-11-02", -1500, "CAFE"),
        ],
    )
    .await?;

    queue.assert_pushed_times::<MatchTransactionsToForecast>(1);
    queue.assert_pushed_where::<MatchTransactionsToForecast>(|job| job.transaction_ids.len() == 2);
    queue.assert_not_pushed::<MatchTransactionToForecast>();

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// with the Forecast flag off
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn with_the_forecast_flag_off_it_queues_nothing_and_stores_nothing_as_transactions_are_booked_edited_and_deleted(
    _app: Application,
) -> laravel::Result<()> {
    let world = world().await?;
    let queue = queue::fake();

    let mut payment = book(&world.checking, "2026-11-01", -90_000, "ALQUILER NOVIEMBRE").await?;
    update!(payment { amount: -90_100_i64 }).await?;
    edited(&payment, &["amount"]).await?;
    deleted(&payment).await?;

    queue.assert_not_pushed::<MatchTransactionToForecast>();
    assert_eq!(matches().await?, 0);

    Ok(())
}

fn app_on_the_database() -> Application {
    app::testing::configure().with_env("FEATURE_STORE", "database").create()
}

#[laravel::test(app = app_on_the_database)]
async fn with_the_forecast_flag_off_it_does_not_resolve_the_flag_for_a_user_without_forecast_lines(
    _app: Application,
) -> laravel::Result<()> {
    let _world = world().await?;
    let other = create!(User::factory() {}).await?;
    let account = checking_of(&other).await?;

    book(&account, "2026-11-01", -90_000, "ALQUILER").await?;

    let stored = db::table("features")
        .filter(col("name").eq("App\\Features\\Forecast") & col("scope").like(format!("%{}", other.id)))
        .count()
        .await?;
    assert_eq!(stored, 0);

    Ok(())
}

#[laravel::test]
async fn with_the_forecast_flag_off_it_matches_nothing_in_the_bulk_job(_app: Application) -> laravel::Result<()> {
    let world = world().await?;
    let payment = charge(&world.checking, "2026-11-01", -90_000, "ALQUILER NOVIEMBRE").await?;

    MatchTransactionsToForecast {
        transaction_ids: vec![payment.id],
    }
    .dispatch()
    .await?;

    assert_eq!(matches().await?, 0);

    Ok(())
}

#[laravel::test]
async fn with_the_forecast_flag_off_it_queues_no_bulk_matching_for_an_import(app: Application) -> laravel::Result<()> {
    let world = onboarded_world().await?;
    let queue = fake_forecast_queue();

    run_import(
        &app,
        &world.user,
        &world.checking,
        vec![import_row("2026-11-01", -90_000, "ALQUILER NOVIEMBRE")],
    )
    .await?;

    queue.assert_not_pushed::<MatchTransactionsToForecast>();

    Ok(())
}
