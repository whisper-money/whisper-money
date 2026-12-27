//! `ai:categorization-eval` (`EvaluateCategorizationCommandTest.php`): the backends scored against
//! the categories users picked by hand. Gemini and Jev are faked: no provider is ever reached.

use app::enums::{CategoryCashflowDirection, CategorySource, CategoryType};
use app::models::{Account, Category, Transaction, User};
use app::services::ai::catalog::CategoryCatalog;
use laravel::http::client::{self as http, Request};
use laravel::model::{create, update};
use laravel::storage;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const GEMINI: &str = "gemini.test/*";
const JEV: &str = "api.typesafe.ai/*";
const CONFIRMATION: &str = "Send them to the selected providers?";

fn configured(env: &[(&'static str, &'static str)]) -> Application {
    let mut config = app::testing::configure()
        .with_env("GEMINI_API_KEY", "test-key")
        .with_env("GEMINI_URL", "https://gemini.test/v1beta/");
    for &(key, value) in env {
        config = config.with_env(key, value);
    }

    config.create()
}

fn gemini_app() -> Application {
    configured(&[])
}

fn priced_gemini_app() -> Application {
    configured(&[("AI_CATEGORIZATION_MODEL", "gemini-2.5-flash")])
}

fn jev_app() -> Application {
    configured(&[("TYPESAFE_API_KEY", "test-key")])
}

/// A consenting user's two hand-categorized transactions, and the catalog index of each category.
struct Ledger {
    user: User,
    mercadona: Transaction,
    burger: Transaction,
    groceries: Category,
    restaurants: Category,
}

async fn ledger() -> laravel::Result<Ledger> {
    let user = User::factory().create().await?;
    user.record_ai_consent().await?;
    let expense = || async {
        create!(Category::factory() {
            user_id: user.id,
            r#type: CategoryType::Expense,
            cashflow_direction: CategoryCashflowDirection::Outflow,
        })
        .await
    };
    let (groceries, restaurants) = (expense().await?, expense().await?);
    let account = create!(Account::factory() { user_id: user.id }).await?;
    let manual = |category: &Category, description: &'static str| {
        let category_id = category.id;
        async move {
            create!(Transaction::factory() {
                user_id: user.id,
                account_id: account.id,
                category_id: Some(category_id),
                category_source: Some(CategorySource::Manual),
                amount: -2500,
                description: description,
            })
            .await
        }
    };
    let mercadona = manual(&groceries, "mercadona compra").await?;
    let burger = manual(&restaurants, "burger king").await?;

    Ok(Ledger {
        user,
        mercadona,
        burger,
        groceries,
        restaurants,
    })
}

async fn index_of(user: &User, category: &Category) -> laravel::Result<usize> {
    let catalog = CategoryCatalog::for_user(user.id).await?;

    Ok(catalog
        .options()
        .iter()
        .find(|option| catalog.category_id_for_index(i64::try_from(option.index).ok()) == Some(category.id))
        .expect("a leaf category")
        .index)
}

/// What Gemini's Interactions API answers with `results`, billing `usage`.
fn gemini_answer(results: &Value, usage: &Value) -> http::FakeResponse {
    http::response().json(json!({
        "id": "interaction",
        "status": "completed",
        "steps": [{ "type": "model_output", "content": [{ "type": "text", "text": json!({ "results": results }).to_string() }] }],
        "usage": usage,
    }))
}

#[laravel::test(app = gemini_app)]
async fn it_scores_gemini_against_the_categories_users_picked_by_hand_without_touching_them(
    app: Application,
) -> laravel::Result<()> {
    let disk = storage::fake("local")?;
    let ledger = ledger().await?;
    // Left out: a user without a consent, and a deleted one with a consent.
    let without_consent = User::factory().create().await?;
    let deleted = User::factory().create().await?;
    deleted.record_ai_consent().await?;
    for excluded in [&without_consent, &deleted] {
        let category = create!(Category::factory() { user_id: excluded.id }).await?;
        create!(Transaction::factory() {
            user_id: excluded.id,
            category_id: Some(category.id),
            category_source: Some(CategorySource::Manual),
        })
        .await?;
    }
    let mut deleted = deleted;
    update!(deleted {
        deleted_at: Some(laravel::now().timestamp())
    })
    .await?;
    let groceries = index_of(&ledger.user, &ledger.groceries).await?;
    let gemini = http::fake().with(
        GEMINI,
        gemini_answer(
            &json!([
                { "ref": ledger.mercadona.id, "category_index": groceries, "confidence": 0.95, "merchant_unambiguous": true },
                { "ref": ledger.burger.id, "category_index": groceries, "confidence": 0.6, "merchant_unambiguous": false },
            ]),
            &json!({}),
        ),
    );

    app.command("ai:categorization-eval --backend=gemini --seed=1")
        .expects_confirmation(CONFIRMATION, true)
        .await
        .assert_successful()
        .assert_output_contains("2 transactions from 1 users")
        .assert_output_contains("0.50 – 0.70")
        .assert_output_contains("1 · 0.0% (0/1)")
        .assert_output_contains("1 · 100.0% (1/1)")
        .assert_output_contains("0 · —");

    gemini.assert_sent_count(1);
    let burger = Transaction::find(ledger.burger.id).await?.expect("the transaction");
    assert_eq!(burger.category_id, Some(ledger.restaurants.id));
    assert_eq!(burger.ai_suggested_category_id, None);
    let folder = disk.path("ai-eval")?.expect("a local disk");
    let csv = std::fs::read_dir(folder)?
        .map(|entry| std::fs::read_to_string(entry.expect("a file").path()))
        .next()
        .expect("the results file")?;
    assert!(csv.contains("gemini_correct"));
    assert_eq!(csv.matches('\n').count(), 3);

    Ok(())
}

#[laravel::test(app = jev_app)]
async fn it_prices_jev_by_the_tokens_it_reports_rate_limited_retries_included(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let ledger = ledger().await?;
    let restaurants = index_of(&ledger.user, &ledger.restaurants).await?;
    let answer = || {
        http::response().json(json!({
            "model": "jev-1.13.0",
            "answers": {
                "category": { "type": "choice", "choice": restaurants.to_string(), "confidence": 0.9 },
                "merchant_unambiguous": { "type": "noul", "noul": 0.9 },
            },
            "usage": { "input_tokens": 1_000_000, "output_tokens": 3 },
        }))
    };
    let jev = http::fake().with(
        JEV,
        http::sequence()
            .push(http::response().status(429).json(json!({ "error": "rate limited" })))
            .push(answer())
            .push(answer()),
    );

    // Two answers of a million input tokens each, at $0.042 a million.
    app.command("ai:categorization-eval --backend=jev --seed=1")
        .expects_confirmation(CONFIRMATION, true)
        .await
        .assert_successful()
        .assert_output_contains("$0.0840");

    jev.assert_sent_count(3);

    Ok(())
}

#[laravel::test(app = priced_gemini_app)]
async fn it_prices_gemini_by_the_full_token_counts_its_response_reports_cached_and_thinking_tokens_included(
    app: Application,
) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let ledger = ledger().await?;
    let groceries = index_of(&ledger.user, &ledger.groceries).await?;
    let restaurants = index_of(&ledger.user, &ledger.restaurants).await?;
    let _gemini = http::fake().with(GEMINI, move |_request: &Request| {
        gemini_answer(
            &json!([
                { "ref": ledger.mercadona.id, "category_index": groceries, "confidence": 0.95, "merchant_unambiguous": true },
                { "ref": ledger.burger.id, "category_index": restaurants, "confidence": 0.95, "merchant_unambiguous": true },
            ]),
            // Cached tokens are inside the input count; thinking tokens are billed as output.
            &json!({
                "total_input_tokens": 1_000_000,
                "total_cached_tokens": 400_000,
                "total_output_tokens": 400_000,
                "total_thought_tokens": 600_000,
            }),
        )
    });

    // $0.30 per million input tokens plus $2.50 per million output tokens.
    app.command("ai:categorization-eval --backend=gemini --seed=1")
        .expects_confirmation(CONFIRMATION, true)
        .await
        .assert_successful()
        .assert_output_contains("$2.8000")
        .assert_output_contains("1,000,000 / 1,000,000");

    Ok(())
}

#[laravel::test(app = gemini_app)]
async fn it_refuses_to_evaluate_jev_without_an_api_key(app: Application) -> laravel::Result<()> {
    let outbound = http::fake();

    app.command("ai:categorization-eval --backend=jev")
        .await
        .assert_failed()
        .assert_error_output_contains("Jev needs TYPESAFE_API_KEY.");

    outbound.assert_nothing_sent();

    Ok(())
}

#[laravel::test(app = gemini_app)]
async fn it_sends_nothing_when_the_evaluation_is_declined(app: Application) -> laravel::Result<()> {
    ledger().await?;
    let outbound = http::fake();

    app.command("ai:categorization-eval --backend=gemini --seed=1")
        .expects_confirmation(CONFIRMATION, false)
        .await
        .assert_failed();

    outbound.assert_nothing_sent();

    Ok(())
}

#[laravel::test(app = gemini_app)]
async fn it_shows_a_backend_named_twice_once_as_php_keys_its_runs(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let ledger = ledger().await?;
    let groceries = index_of(&ledger.user, &ledger.groceries).await?;
    let gemini = http::fake().with(GEMINI, move |_request: &Request| {
        gemini_answer(
            &json!([{ "ref": ledger.mercadona.id, "category_index": groceries, "confidence": 0.95, "merchant_unambiguous": true }]),
            &json!({}),
        )
    });

    let ran = app
        .command("ai:categorization-eval --backend=gemini --backend=gemini --seed=1")
        .expects_confirmation(CONFIRMATION, true)
        .await;

    ran.assert_successful().assert_output_missing("Head to head");
    gemini.assert_sent_count(2);
    let header = ran
        .output()
        .lines()
        .find(|line| line.contains("gemini (n · precision)"))
        .expect("the calibration header");
    assert_eq!(header.matches("gemini").count(), 1);

    Ok(())
}

#[laravel::test(app = gemini_app)]
async fn it_does_not_find_a_deleted_user(app: Application) -> laravel::Result<()> {
    let ledger = ledger().await?;
    let mut user = ledger.user;
    update!(user {
        deleted_at: Some(laravel::now().timestamp())
    })
    .await?;
    let outbound = http::fake();

    for identifier in [user.email.clone(), user.id.to_string()] {
        app.command(&format!("ai:categorization-eval --backend=gemini --user={identifier}"))
            .await
            .assert_failed()
            .assert_error_output_contains("User not found.");
    }
    outbound.assert_nothing_sent();

    Ok(())
}
