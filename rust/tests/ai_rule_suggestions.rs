//! The AI rule suggestions: `RuleSuggestionAggregatorTest.php`, `RuleSuggestionConsolidatorTest.php`,
//! `RuleSuggestionGuardTest.php`, `RuleSuggestionGeneratorTest.php`, `GenerateRuleSuggestionsTest.php`,
//! `GenerateRuleSuggestionsJobTest.php` and `SuggestRulesCommandTest.php`. The model is a faked
//! Gemini: no provider is ever reached.

use crate::support::logs::Logs;
use app::enums::{CategoryType, SuggestionRunStatus};
use app::models::{Account, Category, RuleSuggestion, SuggestionRun, Transaction, User};
use app::services::ai::matcher::{Field, Operator};
use app::services::ai::rule_suggestions::guard::{self, Suggestion, Target};
use app::services::ai::rule_suggestions::{self, aggregator, consolidator, generator};
use app::support::json_encoding;
use laravel::http::client::{self as http, Request};
use laravel::model::create;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const GEMINI: &str = "gemini.test/*";

fn configured(env: &[(&'static str, &'static str)]) -> Application {
    let mut config = app::testing::configure()
        .with_env("GEMINI_API_KEY", "test-key")
        .with_env("GEMINI_URL", "https://gemini.test/v1beta/");
    for &(key, value) in env {
        config = config.with_env(key, value);
    }

    config.create()
}

fn grouping_app() -> Application {
    configured(&[
        ("AI_SUGGESTIONS_MIN_GROUP_COUNT", "3"),
        ("AI_SUGGESTIONS_MAX_GROUPS", "15"),
    ])
}

fn guarded_app() -> Application {
    configured(&[
        ("AI_SUGGESTIONS_CONFIDENCE_FLOOR", "0.7"),
        ("AI_SUGGESTIONS_OVERBROAD_FRACTION", "0.4"),
    ])
}

fn one_group_per_prompt_app() -> Application {
    configured(&[("AI_SUGGESTIONS_GROUP_BATCH_SIZE", "1")])
}

/// What Gemini's Interactions API answers with `structured` as the model's output.
fn answer(structured: &Value) -> http::FakeResponse {
    http::response().json(json!({
        "id": "interaction",
        "status": "completed",
        "steps": [{ "type": "model_output", "content": [{ "type": "text", "text": structured.to_string() }] }],
    }))
}

/// The prompt a request carries: `{transaction_groups, categories}`.
fn prompted(request: &Request) -> Value {
    let text = request.data()["input"][0]["content"][0]["text"]
        .as_str()
        .unwrap_or_default()
        .to_owned();

    serde_json::from_str(&text).unwrap_or_default()
}

fn suggestion(key: &str) -> Value {
    json!({
        "group_key": key,
        "match_field": "creditor_name",
        "match_operator": "equals",
        "match_token": key,
        "category_id": "cat-1",
        "confidence": 0.9,
    })
}

fn group(key: &str) -> Value {
    json!({ "key": key, "field": "creditor_name", "count": 3, "avg_amount": -10.0, "direction": "outflow", "samples": [key] })
}

fn category_options() -> Vec<Value> {
    vec![json!({ "id": "cat-1", "name": "X", "path": "X", "type": "expense", "direction": "outflow", "is_leaf": true })]
}

/// A user with an account, and a way to give them an uncategorized transaction.
struct Ledger {
    user: User,
    account: Account,
}

impl Ledger {
    async fn new() -> laravel::Result<Self> {
        let user = User::factory().create().await?;
        let account = create!(Account::factory() { user_id: user.id }).await?;

        Ok(Self { user, account })
    }

    async fn spend(&self, description: &str, creditor: Option<&str>, amount: i64) -> laravel::Result<Transaction> {
        create!(Transaction::factory() {
            user_id: self.user.id,
            account_id: self.account.id,
            category_id: None,
            creditor_name: creditor.map(str::to_owned),
            debtor_name: None,
            description: description,
            amount: amount,
            currency_code: "EUR",
        })
        .await
    }

    async fn category(&self, name: &str, r#type: CategoryType) -> laravel::Result<Category> {
        create!(Category::factory() { user_id: self.user.id, name: name, r#type: r#type }).await
    }

    /// `RuleSuggestionGuardTest`'s ledger: 6 Mercadona, 4 Netflix and 10 one-off shops, all spent.
    async fn guarded() -> laravel::Result<(Self, Category, Category, Vec<Value>)> {
        let ledger = Self::new().await?;
        for index in 0..6 {
            ledger
                .spend(&format!("MERCADONA COMPRA {index}"), Some("MERCADONA"), -4000)
                .await?;
        }
        for index in 0..4 {
            ledger.spend(&format!("NETFLIX {index}"), None, -1300).await?;
        }
        for index in 0..10 {
            ledger.spend(&format!("VARIOUS SHOP {index}"), None, -1000).await?;
        }
        let groceries = ledger.category("Groceries", CategoryType::Expense).await?;
        let salary = ledger.category("Salary", CategoryType::Income).await?;
        let options = vec![
            json!({ "id": groceries.id, "name": "Groceries", "path": "Groceries", "type": "expense", "direction": "outflow", "is_leaf": true }),
            json!({ "id": salary.id, "name": "Salary", "path": "Salary", "type": "income", "direction": "inflow", "is_leaf": true }),
        ];

        Ok((ledger, groceries, salary, options))
    }

    /// `GenerateRuleSuggestionsTest`'s ledger: 6 Mercadona and 20 one-off merchants.
    async fn generating() -> laravel::Result<(Self, Category)> {
        let ledger = Self::new().await?;
        let groceries = ledger.category("Groceries", CategoryType::Expense).await?;
        for index in 0..6 {
            ledger
                .spend(&format!("MERCADONA {index}"), Some("MERCADONA"), -4000)
                .await?;
        }
        for index in 0..20 {
            ledger.spend(&format!("UNIQUE MERCHANT {index}"), None, -1000).await?;
        }

        Ok((ledger, groceries))
    }
}

/// A model that files Mercadona under `category_id`.
fn mercadona_into(category_id: &str) -> http::HttpFake {
    http::fake().with(
        GEMINI,
        answer(&json!({ "suggestions": [{
            "group_key": "mercadona",
            "match_field": "creditor_name",
            "match_operator": "equals",
            "match_token": "mercadona",
            "category_id": category_id,
            "confidence": 0.95,
        }] })),
    )
}

#[laravel::test(app = grouping_app)]
async fn it_groups_by_counterparty_and_description_filtering_rare_groups(_app: Application) -> laravel::Result<()> {
    let ledger = Ledger::new().await?;
    for index in 0..4 {
        ledger
            .spend(&format!("COMPRA TARJ MERCADONA {index}234"), Some("MERCADONA"), -4210)
            .await?;
    }
    for index in 0..3 {
        ledger
            .spend(&format!("NETFLIX.COM AMSTERDAM {index}99"), None, -1299)
            .await?;
    }
    for _ in 0..2 {
        ledger.spend("RARE SHOP", Some("RARE SHOP"), -500).await?;
    }

    let groups = aggregator::groups_for(ledger.user.id).await?;

    assert_eq!(groups.len(), 2);
    let mercadona = groups
        .iter()
        .find(|group| group["key"] == "mercadona")
        .expect("mercadona");
    assert_eq!(mercadona["field"], "creditor_name");
    assert_eq!(mercadona["count"], 4);
    assert_eq!(mercadona["direction"], "outflow");
    assert_eq!(mercadona["avg_amount"], json!(-42.1));
    let netflix = groups
        .iter()
        .find(|group| group["field"] == "description")
        .expect("netflix");
    assert_eq!(netflix["count"], 3);
    assert!(netflix["key"].as_str().unwrap_or_default().contains("netflix"));

    Ok(())
}

#[laravel::test]
async fn it_builds_a_closed_category_list_with_paths_direction_and_leaf_flags(
    _app: Application,
) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let food = create!(Category::factory() { user_id: user.id, name: "Food" }).await?;
    let groceries = create!(Category::factory() {
        user_id: user.id,
        name: "Groceries",
        parent_id: Some(food.id),
        r#type: food.r#type,
        cashflow_direction: food.cashflow_direction,
    })
    .await?;

    let options = aggregator::category_options(user.id).await?;

    let option = |id| {
        options
            .iter()
            .find(|option| option["id"] == json!(id))
            .expect("an option")
    };
    assert_eq!(option(groceries.id)["path"], "Food > Groceries");
    assert_eq!(option(groceries.id)["is_leaf"], true);
    assert_eq!(option(food.id)["is_leaf"], false);

    Ok(())
}

const CATEGORY: Uuid = Uuid::from_u128(1);
const OTHER_CATEGORY: Uuid = Uuid::from_u128(2);

/// A validated suggestion of `token`, a description `contains` into `CATEGORY` unless changed.
fn candidate(token: &str) -> Suggestion {
    Suggestion {
        group_key: token.to_owned(),
        field: Field::Description,
        operator: Operator::Contains,
        token: token.to_owned(),
        target: Target::Existing(CATEGORY),
        confidence: 0.9,
        group_size: 3,
        sample_descriptions: Vec::new(),
    }
}

fn tokens(suggestions: &[Value]) -> Vec<&str> {
    suggestions
        .iter()
        .map(|suggestion| suggestion["match_token"].as_str().unwrap_or_default())
        .collect()
}

fn kept_tokens(suggestions: &[Suggestion]) -> Vec<&str> {
    suggestions.iter().map(|suggestion| suggestion.token.as_str()).collect()
}

#[test]
fn it_drops_a_narrower_token_already_covered_by_a_broader_one_in_the_same_category() {
    let result = consolidator::consolidate(vec![candidate("endesa"), candidate("endesa energia")]);

    assert_eq!(kept_tokens(&result), ["endesa"]);
}

#[test]
fn it_keeps_overlapping_tokens_that_differ_in_category_match_field_or_operator() {
    let narrowed: [fn(&mut Suggestion); 3] = [
        |narrow| narrow.target = Target::Existing(OTHER_CATEGORY),
        |narrow| narrow.field = Field::CreditorName,
        // Only contains tokens are pruned, never equals.
        |narrow| narrow.operator = Operator::Equals,
    ];
    for change in narrowed {
        let mut narrow = candidate("endesa energia");
        change(&mut narrow);

        assert_eq!(consolidator::consolidate(vec![candidate("endesa"), narrow]).len(), 2);
    }
}

#[test]
fn it_groups_new_category_proposals_by_name_and_direction_when_pruning() {
    let streaming = |token: &str, name: &str| Suggestion {
        target: Target::New {
            name: name.to_owned(),
            direction: "outflow".to_owned(),
        },
        ..candidate(token)
    };

    let result = consolidator::consolidate(vec![
        streaming("netflix", "Streaming"),
        streaming("netflix hd", " streaming "),
    ]);

    assert_eq!(kept_tokens(&result), ["netflix"]);
}

#[test]
fn it_collapses_a_substring_chain_down_to_the_broadest_token() {
    let result = consolidator::consolidate(vec![
        candidate("endesa energia"),
        candidate("endesa"),
        candidate("endesa energia solar"),
    ]);

    assert_eq!(kept_tokens(&result), ["endesa"]);
}

#[laravel::test(app = guarded_app)]
async fn the_guard_keeps_a_valid_suggestion_and_computes_group_size_and_samples(
    _app: Application,
) -> laravel::Result<()> {
    let (ledger, groceries, _, options) = Ledger::guarded().await?;

    let result = guard::validate(
        ledger.user.id,
        &[json!({ "group_key": "mercadona", "match_field": "creditor_name", "match_operator": "equals", "match_token": "MERCADONA", "category_id": groceries.id, "confidence": 0.95 })],
        &options,
    )
    .await?;

    assert_eq!(result.len(), 1);
    assert_eq!(result[0].token, "mercadona");
    assert_eq!(result[0].target, Target::Existing(groceries.id));
    assert_eq!(result[0].group_size, 6);
    assert!(!result[0].sample_descriptions.is_empty());

    Ok(())
}

#[laravel::test(app = guarded_app)]
async fn the_guard_rejects_low_confidence_overbroad_absent_token_and_disallowed_field_suggestions(
    _app: Application,
) -> laravel::Result<()> {
    let (ledger, groceries, _, options) = Ledger::guarded().await?;
    let raw = |key: &str, field: &str, token: &str, confidence: f64| json!({ "group_key": key, "match_field": field, "match_operator": "contains", "match_token": token, "category_id": groceries.id, "confidence": confidence });

    let result = guard::validate(
        ledger.user.id,
        &[
            raw("netflix", "description", "netflix", 0.5),
            raw("shop", "description", "shop", 0.95),
            raw("ghost", "description", "zzzzz", 0.95),
            raw("notes", "notes", "whatever", 0.95),
        ],
        &options,
    )
    .await?;

    assert!(result.is_empty());

    Ok(())
}

#[laravel::test(app = guarded_app)]
async fn the_guard_rejects_a_token_that_only_matches_a_single_transaction(_app: Application) -> laravel::Result<()> {
    let (ledger, groceries, _, options) = Ledger::guarded().await?;

    let result = guard::validate(
        ledger.user.id,
        &[json!({ "group_key": "one-off", "match_field": "description", "match_operator": "contains", "match_token": "mercadona compra 0", "category_id": groceries.id, "confidence": 0.95 })],
        &options,
    )
    .await?;

    assert!(result.is_empty());

    Ok(())
}

#[laravel::test(app = guarded_app)]
async fn the_guard_rejects_a_category_whose_direction_conflicts_with_the_group(
    _app: Application,
) -> laravel::Result<()> {
    let (ledger, _, salary, options) = Ledger::guarded().await?;

    let result = guard::validate(
        ledger.user.id,
        &[json!({ "group_key": "netflix", "match_field": "description", "match_operator": "contains", "match_token": "netflix", "category_id": salary.id, "confidence": 0.95 })],
        &options,
    )
    .await?;

    assert!(result.is_empty());

    Ok(())
}

#[laravel::test(app = guarded_app)]
async fn the_guard_accepts_a_new_category_proposal_when_no_existing_category_is_given(
    _app: Application,
) -> laravel::Result<()> {
    let (ledger, _, _, options) = Ledger::guarded().await?;

    let result = guard::validate(
        ledger.user.id,
        &[json!({ "group_key": "netflix", "match_field": "description", "match_operator": "contains", "match_token": "netflix", "category_id": "", "new_category_name": "Streaming", "confidence": 0.9 })],
        &options,
    )
    .await?;

    assert_eq!(result.len(), 1);
    assert_eq!(
        result[0].target,
        Target::New {
            name: "Streaming".to_owned(),
            direction: "outflow".to_owned(),
        }
    );
    assert_eq!(result[0].group_size, 4);

    Ok(())
}

#[laravel::test(app = guarded_app)]
async fn the_guard_keeps_only_the_most_confident_suggestion_per_identical_matcher(
    _app: Application,
) -> laravel::Result<()> {
    let (ledger, groceries, _, options) = Ledger::guarded().await?;
    let raw = |confidence: f64| json!({ "group_key": "mercadona", "match_field": "creditor_name", "match_operator": "equals", "match_token": "mercadona", "category_id": groceries.id, "confidence": confidence });

    let result = guard::validate(ledger.user.id, &[raw(0.80), raw(0.97)], &options).await?;

    assert_eq!(result.len(), 1);
    assert!((result[0].confidence - 0.97).abs() < f64::EPSILON);

    Ok(())
}

#[laravel::test(app = guarded_app)]
async fn the_guard_rejects_a_short_substring_token_and_keeps_the_same_length_matched_whole(
    _app: Application,
) -> laravel::Result<()> {
    let (ledger, groceries, _, options) = Ledger::guarded().await?;
    for index in 0..3 {
        ledger
            .spend(&format!("TRANSFERENCIA A ABN {index}"), Some("ABN"), -500)
            .await?;
    }

    let result = guard::validate(
        ledger.user.id,
        &[
            json!({ "group_key": "abn", "match_field": "description", "match_operator": "contains", "match_token": "abn", "category_id": groceries.id, "confidence": 0.95 }),
            json!({ "group_key": "abn", "match_field": "creditor_name", "match_operator": "equals", "match_token": "abn", "category_id": groceries.id, "confidence": 0.95 }),
        ],
        &options,
    )
    .await?;

    assert_eq!(result.len(), 1);
    assert_eq!(result[0].operator, Operator::Equals);

    Ok(())
}

/// PHP's `validateOne(array $raw)` throws on a scalar, which fails the run; a list is an array
/// without any of the keys, so it is just rejected.
#[laravel::test(app = guarded_app)]
async fn the_guard_fails_on_an_answer_that_is_not_an_array(_app: Application) -> laravel::Result<()> {
    let (ledger, _, _, options) = Ledger::guarded().await?;

    assert!(
        guard::validate(ledger.user.id, &[json!(["netflix"])], &options)
            .await?
            .is_empty()
    );
    let error = guard::validate(ledger.user.id, &[json!("netflix")], &options)
        .await
        .expect_err("a string is not an array");
    assert!(error.to_string().ends_with("must be of type array, string given"));

    Ok(())
}

#[laravel::test(app = configured_default)]
async fn the_generator_returns_the_structured_suggestions_produced_by_the_model(
    _app: Application,
) -> laravel::Result<()> {
    let http = http::fake().with(GEMINI, answer(&json!({ "suggestions": [suggestion("mercadona")] })));

    let suggestions = generator::generate(&[group("mercadona")], &category_options()).await?;

    assert_eq!(suggestions.len(), 1);
    assert_eq!(suggestions[0]["match_token"], "mercadona");
    assert_eq!(suggestions[0]["category_id"], "cat-1");
    http.assert_sent(|request| {
        let body = request.data();
        body["model"] == "gemini-flash-latest"
            && body["system_instruction"] == generator::INSTRUCTIONS
            && body["response_format"]["schema"] == generator::schema()
            && request.data()["input"][0]["content"][0]["text"]
                == json_encoding::encode_unescaped(
                    &json!({ "transaction_groups": [group("mercadona")], "categories": category_options() }),
                )
    });

    Ok(())
}

fn configured_default() -> Application {
    configured(&[])
}

fn local_ollama() -> Application {
    configured(&[
        ("AI_SUGGESTIONS_PROVIDER", "ollama"),
        ("AI_SUGGESTIONS_MODEL", "gemma3:12b"),
        ("OLLAMA_URL", "http://ollama.test:11434"),
    ])
}

/// The Gemini default is `the_generator_returns_the_structured_suggestions_produced_by_the_model`;
/// this is the dataset's local Ollama, which gets the configured model on its chat API.
#[laravel::test(app = local_ollama)]
async fn the_generator_prompts_the_configured_provider_and_model(_app: Application) -> laravel::Result<()> {
    let http = http::fake().with(
        "ollama.test:11434/*",
        http::response().json(json!({
            "model": "gemma3:12b",
            "message": { "role": "assistant", "content": json!({ "suggestions": [suggestion("alpha")] }).to_string() },
            "done": true,
        })),
    )
    .prevent_stray_requests();

    let suggestions = generator::generate(&[group("alpha")], &category_options()).await?;

    assert_eq!(tokens(&suggestions), ["alpha"]);
    http.assert_sent(|request| {
        request.url() == "http://ollama.test:11434/api/chat" && request.data()["model"] == "gemma3:12b"
    });

    Ok(())
}

#[laravel::test(app = configured_default)]
async fn the_generator_skips_the_model_entirely_when_there_are_no_groups(_app: Application) -> laravel::Result<()> {
    let http = http::fake();

    assert!(generator::generate(&[], &[]).await?.is_empty());
    http.assert_nothing_sent();

    Ok(())
}

#[laravel::test(app = one_group_per_prompt_app)]
async fn the_generator_splits_groups_into_batches_and_merges_their_suggestions(
    _app: Application,
) -> laravel::Result<()> {
    let _http = http::fake().with(GEMINI, |request: &Request| {
        let key = prompted(request)["transaction_groups"][0]["key"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        answer(&json!({ "suggestions": [suggestion(&key)] }))
    });

    let suggestions = generator::generate(&[group("alpha"), group("beta")], &category_options()).await?;

    assert_eq!(tokens(&suggestions), ["alpha", "beta"]);

    Ok(())
}

/// A model that fails on the `boomtoken` group with `failure` and answers the others.
fn failing_on_boomtoken_with(failure: impl Fn() -> http::FakeHandler + Send + Sync + 'static) -> http::HttpFake {
    http::fake().with(GEMINI, move |request: &Request| {
        if prompted(request)["transaction_groups"][0]["key"] == "boomtoken" {
            failure()
        } else {
            answer(&json!({ "suggestions": [suggestion("okkey")] })).into()
        }
    })
}

/// A model that answers the `boomtoken` group with a `status` error and answers the others.
fn failing_on_boomtoken(status: u16) -> http::HttpFake {
    failing_on_boomtoken_with(move || {
        http::response()
            .status(status)
            .json(json!({ "error": { "message": "batch failed" } }))
            .into()
    })
}

#[laravel::test(app = one_group_per_prompt_app)]
async fn the_generator_keeps_successful_batches_when_one_fails_after_its_retry(
    _app: Application,
) -> laravel::Result<()> {
    for status in [400, 503] {
        let http = failing_on_boomtoken(status);

        let suggestions = generator::generate(&[group("boomtoken"), group("goodkey")], &category_options()).await?;

        assert_eq!(tokens(&suggestions), ["okkey"]);
        // The failing batch was tried twice.
        assert_eq!(
            http.sent()
                .iter()
                .filter(|request| prompted(request)["transaction_groups"][0]["key"] == "boomtoken")
                .count(),
            2
        );
    }

    Ok(())
}

#[laravel::test(app = one_group_per_prompt_app)]
async fn the_generator_fails_when_every_batch_fails(_app: Application) -> laravel::Result<()> {
    let _http = http::fake().with(
        GEMINI,
        http::response()
            .status(400)
            .json(json!({ "error": { "message": "no" } })),
    );

    assert!(
        generator::generate(&[group("alpha"), group("beta")], &category_options())
            .await
            .is_err()
    );

    Ok(())
}

#[laravel::test(app = guarded_app)]
async fn a_run_completes_with_its_suggestions_and_what_it_grouped(_app: Application) -> laravel::Result<()> {
    let (ledger, groceries) = Ledger::generating().await?;
    let _http = mercadona_into(&groceries.id.to_string());
    let run = create!(SuggestionRun {
        user_id: ledger.user.id,
        status: SuggestionRunStatus::Pending
    })
    .await?;

    rule_suggestions::run(run.clone()).await?;

    let run = run.fresh().await?.expect("the run");
    assert_eq!(run.status, SuggestionRunStatus::Completed);
    assert!(run.merchants_considered > 0);
    assert!(run.transactions_considered > 0);
    assert_eq!(run.suggestions_count, 1);
    let stored = RuleSuggestion::query()
        .filter(RuleSuggestion::suggestion_run_id.eq(run.id))
        .get()
        .await?;
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].match_token, "mercadona");
    assert_eq!(stored[0].proposed_category_id, Some(groceries.id));
    assert_eq!(stored[0].group_size, 6);

    Ok(())
}

#[laravel::test(app = guarded_app)]
async fn a_run_that_found_nothing_worth_suggesting_keeps_its_counts(_app: Application) -> laravel::Result<()> {
    let (ledger, _) = Ledger::generating().await?;
    let _http = http::fake().with(GEMINI, answer(&json!({ "suggestions": [] })));
    let run = create!(SuggestionRun {
        user_id: ledger.user.id,
        status: SuggestionRunStatus::Pending
    })
    .await?;

    rule_suggestions::run(run.clone()).await?;

    let run = run.fresh().await?.expect("the run");
    assert_eq!(run.status, SuggestionRunStatus::Empty);
    assert!(run.merchants_considered > 0);
    assert_eq!(run.suggestions_count, 0);

    Ok(())
}

#[laravel::test(app = guarded_app)]
async fn a_run_whose_model_failed_is_failed_with_the_error_and_keeps_its_counts(
    _app: Application,
) -> laravel::Result<()> {
    let (ledger, _) = Ledger::generating().await?;
    let _http = http::fake().with(
        GEMINI,
        http::response()
            .status(400)
            .json(json!({ "error": { "message": "no" } })),
    );
    let run = create!(SuggestionRun {
        user_id: ledger.user.id,
        status: SuggestionRunStatus::Pending
    })
    .await?;

    rule_suggestions::run(run.clone()).await?;

    let run = run.fresh().await?.expect("the run");
    assert_eq!(run.status, SuggestionRunStatus::Failed);
    assert!(run.error.is_some_and(|error| !error.is_empty()));
    assert!(run.merchants_considered > 0);

    Ok(())
}

async fn stored_suggestions(run: &SuggestionRun) -> laravel::Result<u64> {
    RuleSuggestion::query()
        .filter(RuleSuggestion::suggestion_run_id.eq(run.id))
        .count()
        .await
}

#[laravel::test(app = guarded_app)]
async fn a_finished_run_delivered_again_is_left_as_it_ended(_app: Application) -> laravel::Result<()> {
    let (ledger, groceries) = Ledger::generating().await?;
    let http = mercadona_into(&groceries.id.to_string());
    let pending = create!(SuggestionRun::factory().pending() { user_id: ledger.user.id }).await?;
    rule_suggestions::run(pending.clone()).await?;
    let prompts = http.sent().len();

    // The second delivery carries the run as it was queued, still pending.
    let run = rule_suggestions::run(pending.clone()).await?;

    assert_eq!(run.status, SuggestionRunStatus::Completed);
    assert_eq!(stored_suggestions(&run).await?, 1);
    assert_eq!(http.sent().len(), prompts);

    for finished in [SuggestionRunStatus::Empty, SuggestionRunStatus::Failed] {
        let run = create!(SuggestionRun::factory() { user_id: ledger.user.id, status: finished }).await?;

        assert_eq!(rule_suggestions::run(run.clone()).await?.status, finished);
        assert_eq!(stored_suggestions(&run).await?, 0);
    }

    Ok(())
}

#[laravel::test(app = guarded_app)]
async fn a_run_delivered_twice_at_once_stores_its_suggestions_once(_app: Application) -> laravel::Result<()> {
    let (ledger, groceries) = Ledger::generating().await?;
    let _http = mercadona_into(&groceries.id.to_string());
    let run = create!(SuggestionRun::factory().pending() { user_id: ledger.user.id }).await?;

    let (first, second) = laravel::task::join!(rule_suggestions::run(run.clone()), rule_suggestions::run(run.clone()));

    assert_eq!(first?.status, SuggestionRunStatus::Completed);
    assert_eq!(second?.status, SuggestionRunStatus::Completed);
    assert_eq!(stored_suggestions(&run).await?, 1);

    Ok(())
}

#[laravel::test(app = guarded_app)]
async fn a_retry_finishes_the_run_its_first_attempt_left_processing(_app: Application) -> laravel::Result<()> {
    let (ledger, groceries) = Ledger::generating().await?;
    let _http = mercadona_into(&groceries.id.to_string());
    let run = create!(SuggestionRun::factory().pending() {
        user_id: ledger.user.id,
        status: SuggestionRunStatus::Processing,
    })
    .await?;

    let run = rule_suggestions::run(run).await?;

    assert_eq!(run.status, SuggestionRunStatus::Completed);
    assert_eq!(run.suggestions_count, 1);
    assert_eq!(stored_suggestions(&run).await?, 1);

    Ok(())
}

#[laravel::test]
async fn a_stuck_run_is_failed_when_its_job_dies_and_a_finished_one_is_left_alone(
    _app: Application,
) -> laravel::Result<()> {
    let stuck = SuggestionRun::factory().pending().create().await?;
    let finished = SuggestionRun::factory().create().await?;

    rule_suggestions::fail_unfinished(&stuck, &laravel::Error::msg("timed out")).await?;
    rule_suggestions::fail_unfinished(&finished, &laravel::Error::msg("late failure")).await?;

    let stuck = stuck.fresh().await?.expect("the run");
    assert_eq!(stuck.status, SuggestionRunStatus::Failed);
    assert_eq!(stuck.error.as_deref(), Some("timed out"));
    let still = finished.fresh().await?.expect("the run");
    assert_eq!(still.status, SuggestionRunStatus::Completed);
    assert_eq!(still.suggestions_count, finished.suggestions_count);

    Ok(())
}

#[laravel::test(app = guarded_app)]
async fn the_command_prints_the_pipeline_output_on_a_dry_run(app: Application) -> laravel::Result<()> {
    let (ledger, groceries) = Ledger::generating().await?;
    let _http = mercadona_into(&groceries.id.to_string());

    app.command(&format!("ai:suggest-rules {}", ledger.user.email))
        .await
        .assert_successful()
        .assert_output_contains("mercadona")
        .assert_error_output_contains("survived the guards");

    let runs = SuggestionRun::query()
        .filter(SuggestionRun::user_id.eq(ledger.user.id))
        .count()
        .await?;
    assert_eq!(runs, 0);

    Ok(())
}

#[laravel::test(app = guarded_app)]
async fn the_command_persists_a_run_with_persist(app: Application) -> laravel::Result<()> {
    let (ledger, groceries) = Ledger::generating().await?;
    let _http = mercadona_into(&groceries.id.to_string());

    app.command(&format!("ai:suggest-rules {} --persist", ledger.user.id))
        .await
        .assert_successful();

    let run = SuggestionRun::first_where(SuggestionRun::user_id.eq(ledger.user.id))
        .await?
        .expect("a run");
    assert_eq!(run.status, SuggestionRunStatus::Completed);
    let suggestions = RuleSuggestion::query()
        .filter(RuleSuggestion::suggestion_run_id.eq(run.id))
        .count()
        .await?;
    assert_eq!(suggestions, 1);

    Ok(())
}

#[laravel::test]
async fn the_command_fails_for_an_unknown_user(app: Application) {
    app.command("ai:suggest-rules nobody@example.com")
        .await
        .assert_failed()
        .assert_error_output_contains("User not found.");
}

#[laravel::test(app = one_group_per_prompt_app)]
async fn the_generator_does_not_report_an_expected_transient_provider_failure(
    _app: Application,
) -> laravel::Result<()> {
    let overloaded: fn() -> http::FakeHandler = || {
        http::response()
            .status(503)
            .json(json!({ "error": { "message": "The model is overloaded." } }))
            .into()
    };
    for failure in [overloaded, http::failed_connection] {
        let _http = failing_on_boomtoken_with(failure);
        let logs = Logs::capture();

        let suggestions = generator::generate(&[group("boomtoken"), group("goodkey")], &category_options()).await?;

        assert_eq!(tokens(&suggestions), ["okkey"]);
        assert!(logs.reported().is_empty(), "{:?}", logs.reported());
    }

    Ok(())
}

#[laravel::test(app = one_group_per_prompt_app)]
async fn the_generator_reports_an_unexpected_batch_failure(_app: Application) -> laravel::Result<()> {
    let _http = failing_on_boomtoken(400);
    let logs = Logs::capture();

    let suggestions = generator::generate(&[group("boomtoken"), group("goodkey")], &category_options()).await?;

    assert_eq!(tokens(&suggestions), ["okkey"]);
    assert_eq!(logs.reported().len(), 1, "{:?}", logs.reported());

    Ok(())
}
