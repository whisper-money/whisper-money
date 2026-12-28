//! The AI categorization: `CategorizeTransactionsTest.php` (Gemini and Jev, faked: no provider is
//! ever reached), the jobs and listener that run it (`CategorizeTransactionWithAi*Test.php`,
//! `CategorizeOnboardingTransactionsJobTest.php`, `RetryTransientAiCategorizationJobTest.php`, the
//! in-process half of `CategorizeUncategorizedTransactionsTest.php`) and `ai:categorize-backfill`
//! (`CategorizeBackfillCommandTest.php`).

use crate::support::logs::Logs;
use app::enums::{CategoryCashflowDirection, CategorySource, CategoryType, ImportAiStatus, RuleOrigin};
use app::events::TransactionCreated;
use app::jobs::ProgressStatus;
use app::jobs::ai::{
    CategorizationProgress, CategorizeImportedTransactionsJob, CategorizeOnboardingTransactionsJob,
    CategorizeTransactionWithAi, CategorizeUncategorizedTransactionsJob, RetryTransientAiCategorizationJob,
};
use app::models::concerns::SoftDeletes;
use app::models::{Account, AutomationRule, Category, Import, Transaction, User};
use app::services::ai::catalog::CategoryCatalog;
use app::services::ai::categorization;
use app::services::ai::gemini::{self, INSTRUCTIONS};
use laravel::http::client::{self as http, Request};
use laravel::lottery::Lottery;
use laravel::model::{create, update};
use laravel::queue;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use serde_json::{Value, json};
use tracing::Level;

const GEMINI: &str = "gemini.test/*";
const JEV: &str = "api.typesafe.ai/*";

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

fn local_ollama_app() -> Application {
    configured(&[
        ("AI_CATEGORIZATION_PROVIDER", "ollama"),
        ("AI_CATEGORIZATION_MODEL", "gemma3:12b"),
        ("OLLAMA_URL", "http://ollama.test:11434"),
    ])
}

fn jev_app() -> Application {
    configured(&[("TYPESAFE_API_KEY", "test-key"), ("AI_CATEGORIZATION_JEV_RATIO", "1.0")])
}

fn split_app() -> Application {
    configured(&[("TYPESAFE_API_KEY", "test-key"), ("AI_CATEGORIZATION_JEV_RATIO", "0.5")])
}

fn keyless_jev_app() -> Application {
    configured(&[("AI_CATEGORIZATION_JEV_RATIO", "1.0")])
}

fn one_per_chunk_app() -> Application {
    configured(&[("AI_CATEGORIZATION_GROUP_BATCH_SIZE", "1")])
}

async fn eligible_user() -> laravel::Result<User> {
    let user = User::factory().onboarded().create().await?;
    user.record_ai_consent().await?;

    Ok(user)
}

async fn expense_category(user: &User) -> laravel::Result<Category> {
    create!(Category::factory() {
        user_id: user.id,
        r#type: CategoryType::Expense,
        cashflow_direction: CategoryCashflowDirection::Outflow,
    })
    .await
}

async fn uncategorized(user: &User) -> laravel::Result<Transaction> {
    let account = create!(Account::factory() { user_id: user.id }).await?;
    create!(Transaction::factory() {
        user_id: user.id,
        account_id: account.id,
        category_id: None,
        category_source: None,
        amount: -4300,
        currency_code: "EUR",
        creditor_name: Some("mercadona".to_owned()),
        debtor_name: None,
        description: "mercadona compra",
    })
    .await
}

async fn fresh(transaction: &Transaction) -> laravel::Result<Transaction> {
    Ok(Transaction::find(transaction.id).await?.expect("the transaction"))
}

/// The index the catalog lists a category under, which is what the models answer with.
async fn leaf_index(user: &User, category: &Category) -> laravel::Result<usize> {
    let catalog = CategoryCatalog::for_user(user.id).await?;

    Ok(catalog
        .options()
        .iter()
        .position(|option| catalog.category_id_for_index(i64::try_from(option.index).ok()) == Some(category.id))
        .expect("a leaf category"))
}

/// What Gemini's Interactions API answers with `text` as the model's output.
fn interaction(text: &str) -> Value {
    json!({
        "id": "interaction",
        "status": "completed",
        "steps": [{ "type": "model_output", "content": [{ "type": "text", "text": text }] }],
    })
}

fn gemini_answer(results: &Value) -> http::FakeResponse {
    http::response().json(interaction(&json!({ "results": results }).to_string()))
}

/// The transactions a categorization prompt sent.
fn prompted(request: &Request) -> Vec<Value> {
    let text = request.data()["input"][0]["content"][0]["text"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let payload: Value = serde_json::from_str(&text).unwrap_or_default();

    payload["transactions"].as_array().cloned().unwrap_or_default()
}

/// A Gemini that places every transaction it is sent in the category at `index`.
fn gemini_placing_everything(index: usize, merchant_unambiguous: bool) -> http::HttpFake {
    http::fake().with(GEMINI, move |request: &Request| {
        let results: Vec<Value> = prompted(request)
            .iter()
            .map(|transaction| {
                json!({
                    "ref": transaction["ref"],
                    "category_index": index,
                    "confidence": 0.95,
                    "merchant_unambiguous": merchant_unambiguous,
                })
            })
            .collect();
        gemini_answer(&json!(results))
    })
}

fn jev_answer(choice: &str, confidence: f64, noul: f64) -> Value {
    json!({
        "model": "jev-latest",
        "answers": {
            "category": { "type": "choice", "choice": choice, "probabilities": { choice: confidence }, "confidence": confidence },
            "merchant_unambiguous": { "type": "noul", "noul": noul },
        },
        "usage": [],
    })
}

#[laravel::test(app = gemini_app)]
async fn it_auto_applies_the_category_when_confidence_clears_the_label_bar(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let category = expense_category(&user).await?;
    let transaction = uncategorized(&user).await?;
    let index = leaf_index(&user, &category).await?;
    let _http = http::fake().with(
        GEMINI,
        gemini_answer(&json!([{ "ref": transaction.id, "category_index": index, "confidence": 0.95, "merchant_unambiguous": true }])),
    );

    let outcomes = categorization::for_transactions(&user, vec![transaction.clone()]).await?;

    let transaction = fresh(&transaction).await?;
    assert_eq!(transaction.category_id, Some(category.id));
    assert_eq!(transaction.category_source, Some(CategorySource::Ai));
    assert_eq!(
        transaction
            .ai_confidence
            .map(|confidence| confidence.to_string())
            .as_deref(),
        Some("0.950")
    );
    assert_eq!(transaction.ai_suggested_category_id, Some(category.id));
    assert!(transaction.ai_suggested_category_at.is_some());
    assert_eq!(transaction.ai_model.as_deref(), Some("gemini-flash-latest"));
    assert_eq!(outcomes.len(), 1);
    assert!(outcomes[0].applied);
    assert!(outcomes[0].merchant_unambiguous);

    Ok(())
}

#[laravel::test(app = gemini_app)]
async fn it_leaves_the_transaction_blank_but_records_the_suggestion_below_the_label_bar(
    _app: Application,
) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let category = expense_category(&user).await?;
    let transaction = uncategorized(&user).await?;
    let index = leaf_index(&user, &category).await?;
    let _http = http::fake().with(
        GEMINI,
        gemini_answer(&json!([{ "ref": transaction.id, "category_index": index, "confidence": 0.5, "merchant_unambiguous": false }])),
    );

    let outcomes = categorization::for_transactions(&user, vec![transaction.clone()]).await?;

    let transaction = fresh(&transaction).await?;
    assert_eq!(transaction.category_id, None);
    assert_eq!(transaction.category_source, None);
    assert_eq!(transaction.ai_suggested_category_id, Some(category.id));
    assert_eq!(
        transaction
            .ai_confidence
            .map(|confidence| confidence.to_string())
            .as_deref(),
        Some("0.500")
    );
    assert!(!outcomes[0].applied);

    Ok(())
}

#[laravel::test(app = gemini_app)]
async fn it_returns_nothing_when_the_user_has_no_leaf_categories(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let transaction = uncategorized(&user).await?;
    let http = http::fake();

    let outcomes = categorization::for_transactions(&user, vec![transaction]).await?;

    assert!(outcomes.is_empty());
    http.assert_nothing_sent();

    Ok(())
}

#[laravel::test(app = gemini_app)]
async fn it_drops_the_chunk_and_schedules_a_retry_on_a_transient_provider_failure(
    _app: Application,
) -> laravel::Result<()> {
    for failure in [http::response().status(503), http::response().status(429)] {
        let user = User::factory().create().await?;
        expense_category(&user).await?;
        let transaction = uncategorized(&user).await?;
        let queue = queue::fake();
        let http = http::fake().with(GEMINI, failure);

        let outcomes = categorization::for_transactions(&user, vec![transaction.clone()]).await?;

        assert!(outcomes.is_empty());
        assert_eq!(fresh(&transaction).await?.category_id, None);
        // Tried once more in place before giving up on the chunk.
        http.assert_sent_count(2);
        queue.assert_pushed_where::<RetryTransientAiCategorizationJob>(|job| {
            job.user.id == user.id && job.delay() == 10.minutes()
        });
    }

    Ok(())
}

#[laravel::test(app = gemini_app)]
async fn an_unreachable_provider_is_transient_too(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    expense_category(&user).await?;
    let transaction = uncategorized(&user).await?;
    let queue = queue::fake();
    let _http = http::fake().with(GEMINI, http::failed_connection());

    let outcomes = categorization::for_transactions(&user, vec![transaction]).await?;

    assert!(outcomes.is_empty());
    queue.assert_pushed::<RetryTransientAiCategorizationJob>();

    Ok(())
}

#[laravel::test(app = gemini_app)]
async fn it_reports_unexpected_failures_and_does_not_schedule_a_retry(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    expense_category(&user).await?;
    let transaction = uncategorized(&user).await?;
    let queue = queue::fake();
    let _http = http::fake().with(
        GEMINI,
        http::response()
            .status(400)
            .json(json!({ "error": { "message": "bad" } })),
    );

    let outcomes = categorization::for_transactions(&user, vec![transaction]).await?;

    assert!(outcomes.is_empty());
    queue.assert_not_pushed::<RetryTransientAiCategorizationJob>();

    Ok(())
}

#[laravel::test(app = gemini_app)]
async fn it_prompts_the_configured_categorization_provider_and_model(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let category = expense_category(&user).await?;
    let transaction = uncategorized(&user).await?;
    let index = leaf_index(&user, &category).await?;
    let http = gemini_placing_everything(index, true);

    categorization::for_transactions(&user, vec![transaction.clone()]).await?;

    http.assert_sent(|request| {
        let body = request.data();
        let sent = prompted(request);
        body["model"] == "gemini-flash-latest"
            && body["system_instruction"] == INSTRUCTIONS
            && body["response_format"]["schema"] == gemini::schema()
            && sent.len() == 1
            && sent[0]
                == json!({
                    "ref": transaction.id,
                    "text": "mercadona compra",
                    "amount": -43,
                    "direction": "outflow",
                    "creditor_name": "mercadona",
                    "debtor_name": null,
                })
    });

    Ok(())
}

/// The dataset's local Ollama: the configured model on Ollama's chat API, whose answer categorizes.
#[laravel::test(app = local_ollama_app)]
async fn it_prompts_a_local_ollama_when_configured(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let category = expense_category(&user).await?;
    let transaction = uncategorized(&user).await?;
    let index = leaf_index(&user, &category).await?;
    let http = http::fake().with("ollama.test:11434/*", move |request: &Request| {
        let user_message = request.data()["messages"][1]["content"].as_str().unwrap_or_default().to_owned();
        let payload: Value = serde_json::from_str(&user_message).unwrap_or_default();
        let results: Vec<Value> = payload["transactions"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|sent| json!({ "ref": sent["ref"], "category_index": index, "confidence": 0.95, "merchant_unambiguous": true }))
            .collect();
        http::response().json(json!({
            "model": "gemma3:12b",
            "message": { "role": "assistant", "content": json!({ "results": results }).to_string() },
            "done": true,
        }))
    })
    .prevent_stray_requests();

    categorization::for_transactions(&user, vec![transaction.clone()]).await?;

    http.assert_sent(|request| {
        request.url() == "http://ollama.test:11434/api/chat" && request.data()["model"] == "gemma3:12b"
    });
    assert_eq!(fresh(&transaction).await?.category_id, Some(category.id));

    Ok(())
}

/// The agent's instructions and schema are the ones PHP's agent prompts with.
#[laravel::test]
async fn the_agent_is_prompted_with_the_recorded_instructions_and_schema(_app: Application) -> laravel::Result<()> {
    let fixture: Value = serde_json::from_str(include_str!("fixtures/ai-prompts.json"))?;
    let sent: Value = serde_json::from_str(fixture["cases"][0]["sent"][0]["body"].as_str().expect("a body"))?;

    assert_eq!(INSTRUCTIONS, fixture["instructions"]);
    assert_eq!(
        serde_json::to_string(&sent["response_format"]["schema"])?,
        serde_json::to_string(&gemini::schema())?
    );

    Ok(())
}

#[laravel::test(app = gemini_app)]
async fn it_skips_results_whose_category_index_does_not_resolve(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    expense_category(&user).await?;
    let transaction = uncategorized(&user).await?;
    let _http = http::fake().with(
        GEMINI,
        gemini_answer(&json!([{ "ref": transaction.id, "category_index": 999, "confidence": 0.99, "merchant_unambiguous": true }])),
    );

    let outcomes = categorization::for_transactions(&user, vec![transaction.clone()]).await?;

    assert!(outcomes.is_empty());
    assert_eq!(fresh(&transaction).await?.category_id, None);

    Ok(())
}

#[laravel::test(app = gemini_app)]
async fn it_scores_a_confidence_outside_0_1_as_zero_and_leaves_the_transaction_uncategorized(
    _app: Application,
) -> laravel::Result<()> {
    for (confidence, merchant_unambiguous) in [(200, true), (-5, false)] {
        let user = User::factory().create().await?;
        let category = expense_category(&user).await?;
        let transaction = uncategorized(&user).await?;
        let index = leaf_index(&user, &category).await?;
        let _http = http::fake().with(
            GEMINI,
            gemini_answer(&json!([{
                "ref": transaction.id,
                "category_index": index,
                "confidence": confidence,
                "merchant_unambiguous": merchant_unambiguous,
            }])),
        );

        let outcomes = categorization::for_transactions(&user, vec![transaction.clone()]).await?;

        let transaction = fresh(&transaction).await?;
        assert_eq!(
            transaction
                .ai_confidence
                .map(|confidence| confidence.to_string())
                .as_deref(),
            Some("0.000")
        );
        assert_eq!(transaction.category_id, None);
        assert_eq!(transaction.ai_suggested_category_id, Some(category.id));
        assert!(outcomes[0].confidence.abs() < f64::EPSILON);
        assert!(!outcomes[0].applied);
    }

    Ok(())
}

#[laravel::test(app = gemini_app)]
async fn it_learns_no_rule_from_an_out_of_scale_confidence(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let category = expense_category(&user).await?;
    let transaction = uncategorized(&user).await?;
    let index = leaf_index(&user, &category).await?;
    let _http = http::fake().with(
        GEMINI,
        gemini_answer(&json!([{ "ref": transaction.id, "category_index": index, "confidence": 200, "merchant_unambiguous": true }])),
    );

    categorization::run(&user, vec![transaction.clone()]).await?;

    let transaction = fresh(&transaction).await?;
    assert_eq!(
        AutomationRule::query()
            .filter(AutomationRule::user_id.eq(user.id))
            .count()
            .await?,
        0
    );
    assert_eq!(transaction.categorized_by_rule_id, None);
    assert_eq!(transaction.category_id, None);

    Ok(())
}

#[laravel::test(app = jev_app)]
async fn jev_is_sent_one_request_per_transaction_with_criteria_limited_to_its_direction(
    _app: Application,
) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let expense = expense_category(&user).await?;
    let income = create!(Category::factory() {
        user_id: user.id,
        r#type: CategoryType::Income,
        cashflow_direction: CategoryCashflowDirection::Inflow,
    })
    .await?;
    let transfers = create!(Category::factory() {
        user_id: user.id,
        r#type: CategoryType::Transfer,
        cashflow_direction: CategoryCashflowDirection::Hidden,
    })
    .await?;
    let (first, second) = (uncategorized(&user).await?, uncategorized(&user).await?);
    let http = http::fake().with(JEV, http::response().json(jev_answer("none", 0.9, 0.8)));

    categorization::for_transactions(&user, vec![first.clone(), second]).await?;

    let mut criteria = serde_json::Map::new();
    for category in [&expense, &income, &transfers] {
        if category.id != income.id {
            criteria.insert(leaf_index(&user, category).await?.to_string(), json!(category.name));
        }
    }
    criteria.insert("none".to_owned(), json!("No category fits"));
    let mut expected: Vec<(String, Value)> = criteria.into_iter().collect();
    expected.sort_by(|left, right| left.0.cmp(&right.0));

    http.assert_sent_count(2);
    http.assert_sent(|request| {
        let body = request.data();
        let mut sent: Vec<(String, Value)> = body["questions"]["category"]["criteria"]
            .as_object()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .collect();
        sent.sort_by(|left, right| left.0.cmp(&right.0));
        request.url() == "https://api.typesafe.ai/v1/systemone"
            && request.has_header("authorization", "Bearer test-key")
            && body["model"] == "jev-latest"
            && body["state"]
                == json!({
                    "text": "mercadona compra",
                    "amount": -43,
                    "direction": "outflow",
                    "creditor_name": "mercadona",
                    "debtor_name": null,
                })
            && body["questions"]["category"]["type"] == "choice"
            && sent == expected
            && body["questions"]["merchant_unambiguous"]["type"] == "noul"
    });

    Ok(())
}

#[laravel::test(app = jev_app)]
async fn jev_applies_the_chosen_category_and_records_itself_as_the_model(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let category = expense_category(&user).await?;
    let transaction = uncategorized(&user).await?;
    let index = leaf_index(&user, &category).await?;
    let _http = http::fake().with(JEV, http::response().json(jev_answer(&index.to_string(), 0.92, 0.8)));

    let outcomes = categorization::for_transactions(&user, vec![transaction.clone()]).await?;

    let transaction = fresh(&transaction).await?;
    assert_eq!(outcomes.len(), 1);
    assert!(outcomes[0].applied);
    assert!(outcomes[0].merchant_unambiguous);
    assert_eq!(transaction.category_id, Some(category.id));
    assert_eq!(
        transaction
            .ai_confidence
            .map(|confidence| confidence.to_string())
            .as_deref(),
        Some("0.920")
    );
    assert_eq!(transaction.ai_model.as_deref(), Some("jev-latest"));

    Ok(())
}

#[laravel::test(app = jev_app)]
async fn jev_treats_a_merchant_score_below_the_threshold_as_ambiguous(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let category = expense_category(&user).await?;
    let transaction = uncategorized(&user).await?;
    let index = leaf_index(&user, &category).await?;
    let _http = http::fake().with(JEV, http::response().json(jev_answer(&index.to_string(), 0.9, 0.4)));

    let outcomes = categorization::for_transactions(&user, vec![transaction]).await?;

    assert!(!outcomes[0].merchant_unambiguous);

    Ok(())
}

#[laravel::test(app = jev_app)]
async fn jev_leaves_the_transaction_untouched_when_it_picks_none(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    expense_category(&user).await?;
    let transaction = uncategorized(&user).await?;
    let _http = http::fake().with(JEV, http::response().json(jev_answer("none", 0.99, 0.8)));

    let outcomes = categorization::for_transactions(&user, vec![transaction.clone()]).await?;

    let transaction = fresh(&transaction).await?;
    assert!(outcomes.is_empty());
    assert_eq!(transaction.category_id, None);
    assert_eq!(transaction.ai_suggested_category_id, None);

    Ok(())
}

#[laravel::test(app = jev_app)]
async fn jev_keeps_the_answered_transactions_and_schedules_a_retry_on_a_transient_failure(
    _app: Application,
) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let category = expense_category(&user).await?;
    let (mut first, second) = (uncategorized(&user).await?, uncategorized(&user).await?);
    let index = leaf_index(&user, &category).await?;
    let queue = queue::fake();
    // The first transaction answers, the second never does.
    let answered = first.id;
    let _http = http::fake().with(JEV, move |request: &Request| {
        let sent_for_first = request.data()["state"]["text"] == format!("first {answered}");
        if sent_for_first {
            http::response().json(jev_answer(&index.to_string(), 0.9, 0.8))
        } else {
            http::response().status(529)
        }
    });
    update!(first {
        description: format!("first {answered}")
    })
    .await?;

    let outcomes = categorization::for_transactions(&user, vec![first.clone(), second.clone()]).await?;

    assert_eq!(outcomes.len(), 1);
    assert_eq!(outcomes[0].transaction.id, first.id);
    assert_eq!(fresh(&second).await?.category_id, None);
    queue.assert_pushed::<RetryTransientAiCategorizationJob>();

    Ok(())
}

#[laravel::test(app = jev_app)]
async fn jev_retries_a_rate_limited_request_in_place_before_deferring_it(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let category = expense_category(&user).await?;
    let transaction = uncategorized(&user).await?;
    let index = leaf_index(&user, &category).await?;
    let queue = queue::fake();
    let http = http::fake().with(
        JEV,
        http::sequence()
            .push(http::response().status(429))
            .push(http::response().json(jev_answer(&index.to_string(), 0.95, 0.8))),
    );

    let outcomes = categorization::for_transactions(&user, vec![transaction.clone()]).await?;

    assert_eq!(outcomes.len(), 1);
    assert_eq!(fresh(&transaction).await?.category_id, Some(category.id));
    http.assert_sent_count(2);
    queue.assert_not_pushed::<RetryTransientAiCategorizationJob>();

    Ok(())
}

#[laravel::test(app = jev_app)]
async fn jev_reports_a_rejected_request_without_scheduling_a_retry(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    expense_category(&user).await?;
    let transaction = uncategorized(&user).await?;
    let queue = queue::fake();
    let http = http::fake().with(
        JEV,
        http::response().status(401).json(json!({ "error": "invalid key" })),
    );

    let outcomes = categorization::for_transactions(&user, vec![transaction]).await?;

    assert!(outcomes.is_empty());
    http.assert_sent_count(1);
    queue.assert_not_pushed::<RetryTransientAiCategorizationJob>();

    Ok(())
}

#[laravel::test(app = split_app)]
async fn a_batch_is_split_between_jev_and_gemini_at_random_by_the_ratio(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let category = expense_category(&user).await?;
    let (first, second) = (uncategorized(&user).await?, uncategorized(&user).await?);
    let index = leaf_index(&user, &category).await?;
    app.scope(async || Lottery::fix([true, false])).await;
    let http = http::fake()
        .with(JEV, http::response().json(jev_answer(&index.to_string(), 0.95, 0.8)))
        .with(
            GEMINI,
            gemini_answer(&json!([{ "ref": second.id, "category_index": index, "confidence": 0.95, "merchant_unambiguous": true }])),
        );

    categorization::for_transactions(&user, vec![first.clone(), second.clone()]).await?;

    http.assert_sent(|request| {
        request.url().starts_with("https://gemini.test/")
            && prompted(request)
                .iter()
                .map(|sent| sent["ref"].clone())
                .collect::<Vec<_>>()
                == [json!(second.id)]
    });
    assert_eq!(
        http.sent()
            .iter()
            .filter(|request| request.url().starts_with("https://api.typesafe.ai/"))
            .count(),
        1
    );
    assert_eq!(fresh(&first).await?.ai_model.as_deref(), Some("jev-latest"));
    assert_eq!(fresh(&second).await?.ai_model.as_deref(), Some("gemini-flash-latest"));

    Ok(())
}

#[laravel::test(app = gemini_app)]
async fn it_stays_on_gemini_when_the_jev_ratio_is_zero(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let category = expense_category(&user).await?;
    let transaction = uncategorized(&user).await?;
    let http = gemini_placing_everything(leaf_index(&user, &category).await?, false);

    categorization::for_transactions(&user, vec![transaction]).await?;

    assert!(
        http.sent()
            .iter()
            .all(|request| request.url().starts_with("https://gemini.test/"))
    );
    http.assert_sent_count(1);

    Ok(())
}

#[laravel::test(app = keyless_jev_app)]
async fn it_falls_back_to_gemini_when_the_ratio_is_set_but_no_key_is(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let category = expense_category(&user).await?;
    let transaction = uncategorized(&user).await?;
    let http = gemini_placing_everything(leaf_index(&user, &category).await?, false);

    categorization::for_transactions(&user, vec![transaction.clone()]).await?;

    assert!(
        http.sent()
            .iter()
            .all(|request| request.url().starts_with("https://gemini.test/"))
    );
    assert_eq!(
        fresh(&transaction).await?.ai_model.as_deref(),
        Some("gemini-flash-latest")
    );

    Ok(())
}

#[laravel::test(app = gemini_app)]
async fn an_eligible_uncategorized_transaction_is_categorized_on_creation(_app: Application) -> laravel::Result<()> {
    let user = eligible_user().await?;
    let category = expense_category(&user).await?;
    let _http = gemini_placing_everything(leaf_index(&user, &category).await?, false);
    let transaction = uncategorized(&user).await?;

    TransactionCreated {
        transaction: transaction.clone(),
    }
    .dispatch()
    .await?;

    let transaction = fresh(&transaction).await?;
    assert_eq!(transaction.category_id, Some(category.id));
    assert_eq!(transaction.category_source, Some(CategorySource::Ai));

    Ok(())
}

#[laravel::test(app = gemini_app)]
async fn nothing_is_queued_on_creation_for_an_ineligible_user_an_onboarding_one_or_a_categorized_row(
    _app: Application,
) -> laravel::Result<()> {
    let queue = queue::fake();
    let without_consent = User::factory().onboarded().create().await?;
    let onboarding = User::factory().create().await?;
    onboarding.record_ai_consent().await?;
    let eligible = eligible_user().await?;
    let category = expense_category(&eligible).await?;
    let mut categorized = uncategorized(&eligible).await?;
    update!(categorized {
        category_id: Some(category.id),
        category_source: Some(CategorySource::Manual)
    })
    .await?;

    for transaction in [
        uncategorized(&without_consent).await?,
        uncategorized(&onboarding).await?,
        categorized,
    ] {
        TransactionCreated { transaction }.dispatch().await?;
    }

    queue.assert_not_pushed::<CategorizeTransactionWithAi>();

    Ok(())
}

#[laravel::test(app = gemini_app)]
async fn an_ai_categorization_job_is_queued_for_an_eligible_uncategorized_transaction(
    _app: Application,
) -> laravel::Result<()> {
    let user = eligible_user().await?;
    let transaction = uncategorized(&user).await?;
    let queue = queue::fake();

    TransactionCreated {
        transaction: transaction.clone(),
    }
    .dispatch()
    .await?;

    queue.assert_pushed_where::<CategorizeTransactionWithAi>(|job| {
        job.transaction_id == transaction.id && job.queue() == "ai"
    });

    Ok(())
}

#[laravel::test(app = gemini_app)]
async fn the_onboarding_job_categorizes_what_the_rules_left_and_nothing_else(_app: Application) -> laravel::Result<()> {
    let user = eligible_user().await?;
    let category = expense_category(&user).await?;
    let _http = gemini_placing_everything(leaf_index(&user, &category).await?, false);
    let pending = [
        uncategorized(&user).await?,
        uncategorized(&user).await?,
        uncategorized(&user).await?,
    ];
    let mut by_rule = uncategorized(&user).await?;
    update!(by_rule {
        category_id: Some(category.id),
        category_source: Some(CategorySource::Rule)
    })
    .await?;

    CategorizeOnboardingTransactionsJob { user: user.clone() }
        .dispatch()
        .await?;

    for transaction in &pending {
        let transaction = fresh(transaction).await?;
        assert_eq!(transaction.category_id, Some(category.id));
        assert_eq!(transaction.category_source, Some(CategorySource::Ai));
    }
    assert_eq!(fresh(&by_rule).await?.category_source, Some(CategorySource::Rule));

    Ok(())
}

#[laravel::test(app = gemini_app)]
async fn the_categorization_jobs_do_nothing_for_a_user_the_gate_turns_away(_app: Application) -> laravel::Result<()> {
    let user = User::factory().onboarded().create().await?;
    expense_category(&user).await?;
    let transaction = uncategorized(&user).await?;
    let http = http::fake();

    CategorizeOnboardingTransactionsJob { user: user.clone() }
        .dispatch()
        .await?;
    RetryTransientAiCategorizationJob { user: user.clone() }
        .dispatch()
        .await?;

    assert_eq!(fresh(&transaction).await?.category_id, None);
    http.assert_nothing_sent();

    Ok(())
}

#[laravel::test(app = gemini_app)]
async fn the_retry_categorizes_the_still_pending_transactions_of_a_consenting_user(
    _app: Application,
) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    user.record_ai_consent().await?;
    let category = expense_category(&user).await?;
    let transaction = uncategorized(&user).await?;
    let _http = gemini_placing_everything(leaf_index(&user, &category).await?, true);

    RetryTransientAiCategorizationJob { user: user.clone() }
        .dispatch()
        .await?;

    let transaction = fresh(&transaction).await?;
    assert_eq!(transaction.category_id, Some(category.id));
    assert_eq!(transaction.category_source, Some(CategorySource::Ai));

    Ok(())
}

#[laravel::test(app = gemini_app)]
async fn the_backfill_records_its_progress(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    user.record_ai_consent().await?;
    let category = expense_category(&user).await?;
    let _http = gemini_placing_everything(leaf_index(&user, &category).await?, false);
    uncategorized(&user).await?;
    uncategorized(&user).await?;

    CategorizeUncategorizedTransactionsJob {
        user: user.clone(),
        job_id: "job-run-1".to_owned(),
    }
    .dispatch()
    .await?;

    let progress =
        CategorizationProgress::get(&CategorizeUncategorizedTransactionsJob::cache_key(user.id, "job-run-1"))
            .await
            .expect("the progress");
    assert_eq!(progress.status, ProgressStatus::Done);
    assert_eq!((progress.total, progress.processed, progress.applied), (2, 2, 2));

    Ok(())
}

#[laravel::test(app = one_per_chunk_app)]
async fn the_backfill_categorizes_the_most_recent_transactions_first(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    user.record_ai_consent().await?;
    let category = expense_category(&user).await?;
    let http = gemini_placing_everything(leaf_index(&user, &category).await?, false);
    let mut dated = Vec::new();
    for date in ["2026-01-01", "2026-06-01", "2026-03-01"] {
        let mut transaction = uncategorized(&user).await?;
        let date: laravel::time::civil::Date = date.parse()?;
        update!(transaction { transaction_date: date }).await?;
        dated.push(transaction.id);
    }

    CategorizeUncategorizedTransactionsJob {
        user: user.clone(),
        job_id: "order-job".to_owned(),
    }
    .dispatch()
    .await?;

    let order: Vec<Value> = http
        .sent()
        .iter()
        .flat_map(prompted)
        .map(|sent| sent["ref"].clone())
        .collect();
    assert_eq!(order, [json!(dated[1]), json!(dated[2]), json!(dated[0])]);

    Ok(())
}

#[laravel::test(app = gemini_app)]
async fn an_import_s_leftovers_are_categorized_once_it_is_done(_app: Application) -> laravel::Result<()> {
    let user = eligible_user().await?;
    let category = expense_category(&user).await?;
    let _http = gemini_placing_everything(leaf_index(&user, &category).await?, false);
    let import = create!(Import::factory() { user_id: user.id }).await?;
    let mut imported = uncategorized(&user).await?;
    update!(imported {
        import_id: Some(import.id)
    })
    .await?;
    let elsewhere = uncategorized(&user).await?;

    CategorizeImportedTransactionsJob { import: import.clone() }
        .dispatch()
        .await?;

    assert_eq!(fresh(&imported).await?.category_id, Some(category.id));
    assert_eq!(fresh(&elsewhere).await?.category_id, None);
    let stats = Import::find(import.id)
        .await?
        .expect("the import")
        .stats
        .unwrap_or_default();
    assert_eq!(stats["ai"]["status"], json!(ImportAiStatus::Done));
    assert_eq!(
        (stats["ai"]["total"].clone(), stats["ai"]["applied"].clone()),
        (json!(1), json!(1))
    );
    assert_eq!(stats["uncategorized"], 0);

    Ok(())
}

#[laravel::test(app = gemini_app)]
async fn an_undone_import_is_not_categorized(_app: Application) -> laravel::Result<()> {
    let user = eligible_user().await?;
    expense_category(&user).await?;
    let http = http::fake();
    let import = create!(Import::factory() { user_id: user.id, undone_at: Some(laravel::now().timestamp()) }).await?;

    CategorizeImportedTransactionsJob { import: import.clone() }
        .dispatch()
        .await?;

    http.assert_nothing_sent();
    let stats = Import::find(import.id)
        .await?
        .expect("the import")
        .stats
        .unwrap_or_default();
    assert_eq!(stats["ai"]["status"], json!(ImportAiStatus::Unavailable));

    Ok(())
}

#[laravel::test(app = gemini_app)]
async fn the_backfill_command_categorizes_and_learns_rules(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    user.record_ai_consent().await?;
    let category = expense_category(&user).await?;
    let transactions = [
        uncategorized(&user).await?,
        uncategorized(&user).await?,
        uncategorized(&user).await?,
    ];
    let _http = gemini_placing_everything(0, true);

    app.command(&format!("ai:categorize-backfill {}", user.id))
        .await
        .assert_successful();

    for transaction in &transactions {
        let transaction = fresh(transaction).await?;
        assert_eq!(transaction.category_id, Some(category.id));
        assert_eq!(transaction.category_source, Some(CategorySource::Ai));
    }
    let learned = AutomationRule::query()
        .filter(
            AutomationRule::user_id.eq(user.id)
                & AutomationRule::origin.eq(RuleOrigin::Ai)
                & AutomationRule::not_deleted(),
        )
        .count()
        .await?;
    assert_eq!(learned, 1);

    Ok(())
}

#[laravel::test(app = gemini_app)]
async fn the_backfill_command_refuses_an_ineligible_user_and_reports_nothing_to_do(
    app: Application,
) -> laravel::Result<()> {
    let ineligible = User::factory().create().await?;
    expense_category(&ineligible).await?;
    let transaction = uncategorized(&ineligible).await?;
    let done = User::factory().create().await?;
    done.record_ai_consent().await?;
    let http = http::fake();

    app.command(&format!("ai:categorize-backfill {}", ineligible.email))
        .await
        .assert_exit_code(1);
    app.command(&format!("ai:categorize-backfill {}", done.id))
        .await
        .assert_successful()
        .assert_error_output_contains("No uncategorized transactions to backfill.");
    app.command(&format!("ai:categorize-backfill {}", Uuid::nil()))
        .await
        .assert_exit_code(1);

    assert_eq!(fresh(&transaction).await?.category_id, None);
    http.assert_nothing_sent();

    Ok(())
}

#[laravel::test(app = gemini_app)]
async fn it_logs_the_raw_value_when_the_confidence_is_out_of_range(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let category = expense_category(&user).await?;
    let transaction = uncategorized(&user).await?;
    let index = leaf_index(&user, &category).await?;
    let _http = http::fake().with(
        GEMINI,
        gemini_answer(&json!([{
            "ref": transaction.id,
            "category_index": index,
            "confidence": 200,
            "merchant_unambiguous": true,
        }])),
    );
    let logs = Logs::capture();

    categorization::for_transactions(&user, vec![transaction.clone()]).await?;

    let transaction_id = transaction.id.to_string();
    let warnings = logs.at(Level::WARN);
    assert!(
        warnings.iter().any(|logged| {
            logged.field("message") == Some("AI categorization returned an out-of-range confidence")
                && logged.field("transaction_id") == Some(transaction_id.as_str())
                && logged.field("confidence") == Some("200.0")
        }),
        "{warnings:?}"
    );

    Ok(())
}
