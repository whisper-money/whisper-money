//! The review of the AI's rule suggestions: `ApplyRuleSuggestionsTest.php` and the cases of
//! `RuleSuggestionControllerTest.php` that fake the model (here a faked Gemini: no provider is ever
//! reached). The rest of that file runs against this app as it is.

use app::enums::{CategoryCashflowDirection, CategoryType, RuleSuggestionStatus, SuggestionRunStatus};
use app::models::{Account, AutomationRule, Category, Label, RuleSuggestion, SuggestionRun, Transaction, User};
use app::services::ai::matcher::{Field, Operator, TokenCondition};
use app::services::ai::rule_suggestions::apply::{self, AcceptedGroup, CategoryTarget, Summary};
use laravel::http::client as http;
use laravel::model::create;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

fn configured() -> Application {
    app::testing::configure()
        .with_env("GEMINI_API_KEY", "test-key")
        .with_env("GEMINI_URL", "https://gemini.test/v1beta/")
        .with_env("AI_SUGGESTIONS_MIN_TRANSACTIONS", "50")
        .with_env("AI_SUGGESTIONS_CONFIDENCE_FLOOR", "0.7")
        .with_env("AI_SUGGESTIONS_OVERBROAD_FRACTION", "0.4")
        .with_env("AI_SUGGESTIONS_MIN_MATCH_COUNT", "1")
        .create()
}

/// Gemini answering every prompt with one suggestion: MERCADONA into `category_id`.
fn model_suggesting_mercadona(category_id: Uuid) -> http::HttpFake {
    let structured = json!({ "suggestions": [{
        "group_key": "mercadona",
        "match_field": "creditor_name",
        "match_operator": "equals",
        "match_token": "mercadona",
        "category_id": category_id,
        "confidence": 0.95,
    }]});
    http::fake().with(
        "gemini.test/*",
        http::response().json(json!({
            "id": "interaction",
            "status": "completed",
            "steps": [{ "type": "model_output", "content": [{ "type": "text", "text": structured.to_string() }] }],
        })),
    )
}

struct Setup {
    user: User,
    account: Account,
}

async fn onboarding_user() -> laravel::Result<Setup> {
    let user = User::factory().not_onboarded().create().await?;
    let account = create!(Account::factory() { user_id: user.id }).await?;

    Ok(Setup { user, account })
}

async fn transaction(
    setup: &Setup,
    creditor_name: Option<&str>,
    description: &str,
    amount: i64,
) -> laravel::Result<Transaction> {
    create!(Transaction::factory() {
        user_id: setup.user.id,
        account_id: setup.account.id,
        category_id: None,
        creditor_name: creditor_name.map(str::to_owned),
        description: description,
        amount: amount,
    })
    .await
}

/// Six MERCADONA charges and `filler` one-off merchants.
async fn seed_transactions(setup: &Setup, filler: usize) -> laravel::Result<()> {
    for index in 0..6 {
        transaction(setup, Some("MERCADONA"), &format!("MERCADONA {index}"), -4000).await?;
    }
    for index in 0..filler {
        transaction(setup, None, &format!("UNIQUE MERCHANT {index}"), -1000).await?;
    }

    Ok(())
}

async fn category(user: &User, name: &str) -> laravel::Result<Category> {
    create!(Category::factory() { user_id: user.id, name: name, r#type: CategoryType::Expense }).await
}

fn condition(field: Field, operator: Operator, token: &str) -> TokenCondition {
    TokenCondition {
        field,
        operator,
        token: token.to_owned(),
    }
}

fn group(conditions: Vec<TokenCondition>, category_id: Uuid, confidence: f64) -> AcceptedGroup {
    AcceptedGroup {
        conditions,
        target: CategoryTarget::Existing(category_id),
        confidence,
    }
}

fn mercadona() -> Vec<TokenCondition> {
    vec![condition(Field::CreditorName, Operator::Equals, "mercadona")]
}

async fn rules_of(user: &User) -> laravel::Result<Vec<AutomationRule>> {
    AutomationRule::query()
        .filter(AutomationRule::user_id.eq(user.id))
        .get()
        .await
}

async fn category_of(transaction: &Transaction) -> laravel::Result<Option<Uuid>> {
    Ok(Transaction::query()
        .filter(Transaction::id.eq(transaction.id))
        .first()
        .await?
        .and_then(|transaction| transaction.category_id))
}

#[laravel::test(app = configured)]
async fn it_creates_a_rule_and_categorizes_matching_uncategorized_transactions(
    _app: Application,
) -> laravel::Result<()> {
    let setup = onboarding_user().await?;
    let groceries = category(&setup.user, "Groceries").await?;
    let mut transactions = Vec::new();
    for index in 1..=5 {
        transactions.push(transaction(&setup, Some("MERCADONA"), &format!("MERCADONA {index}"), -4000).await?);
    }

    let summary = apply::apply(&setup.user, vec![group(mercadona(), groceries.id, 0.95)], true).await?;

    assert_eq!(
        summary,
        Summary {
            rules_created: 1,
            transactions_categorized: 5
        }
    );
    let rules = rules_of(&setup.user).await?;
    assert_eq!(rules[0].action_category_id, Some(groceries.id));
    assert_eq!(
        rules[0].rules_json,
        json!({ "==": [{ "var": "creditor_name" }, "mercadona"] })
    );
    assert_eq!(rules[0].title, "Mercadona → Groceries");
    for transaction in &transactions {
        assert_eq!(category_of(transaction).await?, Some(groceries.id));
    }

    Ok(())
}

#[laravel::test(app = configured)]
async fn it_merges_values_heading_to_the_same_category_into_one_or_rule(_app: Application) -> laravel::Result<()> {
    let setup = onboarding_user().await?;
    let online = category(&setup.user, "Online services").await?;
    for index in 1..=2 {
        transaction(&setup, None, &format!("LARAVEL FORGE {index}"), -1200).await?;
    }
    for index in 1..=3 {
        transaction(&setup, None, &format!("DIGITALOCEAN {index}"), -500).await?;
    }

    let conditions = vec![
        condition(Field::Description, Operator::Contains, "laravel forge"),
        condition(Field::Description, Operator::Contains, "digitalocean"),
    ];
    let summary = apply::apply(&setup.user, vec![group(conditions, online.id, 0.95)], true).await?;

    assert_eq!(
        summary,
        Summary {
            rules_created: 1,
            transactions_categorized: 5
        }
    );
    assert_eq!(
        rules_of(&setup.user).await?[0].rules_json,
        json!({ "or": [
            { "in": ["laravel forge", { "var": "description" }] },
            { "in": ["digitalocean", { "var": "description" }] },
        ]}),
    );

    Ok(())
}

#[laravel::test(app = configured)]
async fn it_creates_a_proposed_new_category_before_applying_the_rule(_app: Application) -> laravel::Result<()> {
    let setup = onboarding_user().await?;
    for index in 1..=4 {
        transaction(&setup, None, &format!("NETFLIX {index}"), -1300).await?;
    }

    let summary = apply::apply(
        &setup.user,
        vec![AcceptedGroup {
            conditions: vec![condition(Field::Description, Operator::Contains, "netflix")],
            target: CategoryTarget::New {
                name: "Streaming".to_owned(),
                direction: CategoryCashflowDirection::Outflow,
            },
            confidence: 0.9,
        }],
        true,
    )
    .await?;

    let streaming = Category::query()
        .filter(Category::user_id.eq(setup.user.id) & Category::name.eq("Streaming"))
        .first()
        .await?
        .expect("the proposed category");
    assert_eq!(streaming.r#type, CategoryType::Expense);
    assert_eq!(streaming.cashflow_direction, CategoryCashflowDirection::Outflow);
    assert_eq!(summary.transactions_categorized, 4);

    Ok(())
}

#[laravel::test(app = configured)]
async fn it_creates_the_rule_but_does_not_categorize_when_apply_to_existing_is_false(
    _app: Application,
) -> laravel::Result<()> {
    let setup = onboarding_user().await?;
    let groceries = category(&setup.user, "Groceries").await?;
    let mercadona_charge = transaction(&setup, Some("MERCADONA"), "MERCADONA", -4000).await?;

    let summary = apply::apply(&setup.user, vec![group(mercadona(), groceries.id, 0.95)], false).await?;

    assert_eq!(
        summary,
        Summary {
            rules_created: 1,
            transactions_categorized: 0
        }
    );
    assert_eq!(category_of(&mercadona_charge).await?, None);

    Ok(())
}

#[laravel::test(app = configured)]
async fn it_lets_the_more_specific_rule_win_an_overlapping_transaction(_app: Application) -> laravel::Result<()> {
    let setup = onboarding_user().await?;
    let groceries = category(&setup.user, "Groceries").await?;
    let streaming = category(&setup.user, "Streaming").await?;
    let bundle = transaction(&setup, None, "MERCADONA NETFLIX BUNDLE", -4000).await?;
    for index in 1..=2 {
        transaction(&setup, None, &format!("MERCADONA {index}"), -4000).await?;
    }

    let broad = group(
        vec![condition(Field::Description, Operator::Contains, "mercadona")],
        groceries.id,
        0.95,
    );
    let narrow = group(
        vec![condition(Field::Description, Operator::Contains, "netflix")],
        streaming.id,
        0.80,
    );
    apply::apply(&setup.user, vec![broad, narrow], true).await?;

    assert_eq!(category_of(&bundle).await?, Some(streaming.id));

    Ok(())
}

#[laravel::test(app = configured)]
async fn it_generates_persists_and_returns_suggestions_for_an_eligible_user(app: Application) -> laravel::Result<()> {
    let setup = onboarding_user().await?;
    let groceries = category(&setup.user, "Groceries").await?;
    setup.user.record_ai_consent().await?;
    seed_transactions(&setup, 44).await?;
    let _model = model_suggesting_mercadona(groceries.id);

    let response = app.post("/ai/rule-suggestions/generate").acting_as(&setup.user).await;

    response.assert_ok();
    let body = response.json();
    assert_eq!(body["run"]["status"], json!(SuggestionRunStatus::Completed));
    assert_eq!(body["run"]["suggestions_count"], json!(1));
    assert_eq!(body["suggestions"][0]["values"][0]["match_token"], json!("mercadona"));
    assert_eq!(body["suggestions"][0]["proposed_category"]["id"], json!(groceries.id));
    assert_eq!(body["suggestions"][0]["group_size"], json!(6));

    Ok(())
}

#[laravel::test(app = configured)]
async fn it_accepts_suggestions_and_applies_them_immediately_during_onboarding(
    app: Application,
) -> laravel::Result<()> {
    let setup = onboarding_user().await?;
    let groceries = category(&setup.user, "Groceries").await?;
    setup.user.record_ai_consent().await?;
    seed_transactions(&setup, 44).await?;
    let _model = model_suggesting_mercadona(groceries.id);

    let generated = app
        .post("/ai/rule-suggestions/generate")
        .acting_as(&setup.user)
        .await
        .json();
    let ids: Vec<Value> = generated["suggestions"][0]["values"]
        .as_array()
        .expect("the card's values")
        .iter()
        .map(|value| value["id"].clone())
        .collect();

    app.post("/ai/rule-suggestions/accept")
        .acting_as(&setup.user)
        .json(json!({ "suggestions": [{
            "ids": ids,
            "values": [{ "match_field": "creditor_name", "match_operator": "equals", "match_token": "mercadona" }],
            "proposed_category_id": groceries.id,
        }]}))
        .await
        .assert_ok()
        .assert_json(json!({
            "summary": { "rules_created": 1, "transactions_categorized": 6 },
            "applied_to_existing": true,
        }));

    assert_eq!(rules_of(&setup.user).await?.len(), 1);
    let filed = Transaction::query()
        .filter(
            Transaction::user_id.eq(setup.user.id)
                & Transaction::creditor_name.eq("MERCADONA")
                & Transaction::category_id.eq(groceries.id),
        )
        .count()
        .await?;
    assert_eq!(filed, 6);
    let statuses: Vec<RuleSuggestionStatus> = RuleSuggestion::query()
        .get()
        .await?
        .into_iter()
        .map(|row| row.status)
        .collect();
    assert_eq!(statuses, vec![RuleSuggestionStatus::Accepted]);

    Ok(())
}

/// The suggestions the user left out are dismissed, and a rule is made only out of the ones still
/// pending.
#[laravel::test(app = configured)]
async fn it_dismisses_the_suggestions_left_out_and_skips_the_ones_already_reviewed(
    app: Application,
) -> laravel::Result<()> {
    let setup = onboarding_user().await?;
    let groceries = category(&setup.user, "Groceries").await?;
    setup.user.record_ai_consent().await?;
    seed_transactions(&setup, 4).await?;
    let run = create!(SuggestionRun::factory() { user_id: setup.user.id }).await?;
    let accepted =
        create!(RuleSuggestion::factory() { suggestion_run_id: run.id, proposed_category_id: Some(groceries.id) })
            .await?;
    let left_out = create!(RuleSuggestion::factory() { suggestion_run_id: run.id }).await?;
    let reviewed = create!(RuleSuggestion::factory() {
        suggestion_run_id: run.id,
        status: RuleSuggestionStatus::Accepted,
    })
    .await?;
    let value = json!({ "match_field": "creditor_name", "match_operator": "equals", "match_token": "  MERCADONA " });

    app.post("/ai/rule-suggestions/accept")
        .acting_as(&setup.user)
        .json(json!({ "suggestions": [
            { "ids": [accepted.id], "values": [value], "proposed_category_id": groceries.id },
            { "ids": [reviewed.id], "values": [value], "proposed_category_id": groceries.id },
        ]}))
        .await
        .assert_ok()
        .assert_json(json!({ "summary": { "rules_created": 1, "transactions_categorized": 6 } }));

    let status_of = async |suggestion: &RuleSuggestion| -> laravel::Result<RuleSuggestionStatus> {
        Ok(RuleSuggestion::query()
            .filter(RuleSuggestion::id.eq(suggestion.id))
            .first()
            .await?
            .expect("the row")
            .status)
    };
    assert_eq!(status_of(&accepted).await?, RuleSuggestionStatus::Accepted);
    assert_eq!(status_of(&left_out).await?, RuleSuggestionStatus::Dismissed);
    assert_eq!(
        rules_of(&setup.user).await?[0].rules_json,
        json!({ "==": [{ "var": "creditor_name" }, "mercadona"] })
    );

    Ok(())
}

#[laravel::test(app = configured)]
async fn it_validates_the_accepted_groups_as_laravel_does(app: Application) -> laravel::Result<()> {
    let setup = onboarding_user().await?;
    let someone_else = User::factory().create().await?;
    let theirs = category(&someone_else, "Theirs").await?;

    let response = app
        .post("/ai/rule-suggestions/accept")
        .acting_as(&setup.user)
        .json(json!({ "suggestions": [
            {
                "ids": ["not-a-uuid"],
                "values": [{ "match_field": "amount", "match_operator": 3, "match_token": "x".repeat(256) }],
                "proposed_category_id": theirs.id,
                "new_category_direction": "sideways",
            },
            { "values": "nope" },
        ]}))
        .await;

    response.assert_unprocessable();
    assert_eq!(
        response.json()["errors"],
        json!({
            "suggestions.1.ids": ["The suggestions.1.ids field is required."],
            "suggestions.0.ids.0": ["The suggestions.0.ids.0 field must be a valid UUID."],
            "suggestions.1.values": ["The suggestions.1.values field must be an array."],
            "suggestions.0.values.0.match_field": ["The selected suggestions.0.values.0.match_field is invalid."],
            "suggestions.0.values.0.match_operator": [
                "The suggestions.0.values.0.match_operator field must be a string.",
                "The selected suggestions.0.values.0.match_operator is invalid.",
            ],
            "suggestions.0.values.0.match_token": [
                "The suggestions.0.values.0.match_token field must not be greater than 255 characters.",
            ],
            "suggestions.0.proposed_category_id": ["The selected suggestions.0.proposed_category_id is invalid."],
            "suggestions.0.new_category_direction": ["The selected suggestions.0.new_category_direction is invalid."],
            "suggestions.1.proposed_category_id": ["Each suggestion needs an existing category or a new category name."],
        }),
    );

    Ok(())
}

#[laravel::test(app = configured)]
async fn it_asks_for_conditions_to_preview(app: Application) -> laravel::Result<()> {
    let setup = onboarding_user().await?;

    let response = app
        .post("/ai/rule-suggestions/preview")
        .acting_as(&setup.user)
        .json(json!({ "conditions": [] }))
        .await;

    response.assert_unprocessable();
    assert_eq!(
        response.json()["errors"],
        json!({ "conditions": ["The conditions field is required."] }),
    );

    Ok(())
}

/// A request without a body is checked as an empty form, as PHP checks it.
#[laravel::test(app = configured)]
async fn it_asks_for_suggestions_when_the_body_is_empty(app: Application) -> laravel::Result<()> {
    let setup = onboarding_user().await?;

    let response = app
        .post("/ai/rule-suggestions/accept")
        .acting_as(&setup.user)
        .header("Accept", "application/json")
        .await;

    response.assert_unprocessable();
    assert_eq!(
        response.json()["errors"],
        json!({ "suggestions": ["The suggestions field is required."] }),
    );

    Ok(())
}

#[laravel::test(app = configured)]
async fn it_previews_the_most_recent_matches_first(app: Application) -> laravel::Result<()> {
    let setup = onboarding_user().await?;
    seed_transactions(&setup, 3).await?;

    let response = app
        .post("/ai/rule-suggestions/preview")
        .acting_as(&setup.user)
        .json(json!({ "conditions": [
            { "match_field": "creditor_name", "match_operator": "equals", "match_token": "Mercadona" },
            { "match_field": "description", "match_operator": "contains", "match_token": "merchant 2" },
        ]}))
        .await;

    response.assert_ok();
    let body = response.json();
    assert_eq!(body["match_count"], json!(7));
    assert_eq!(body["total_uncategorized"], json!(9));
    let dates: Vec<&str> = body["transactions"]
        .as_array()
        .expect("the matches")
        .iter()
        .map(|transaction| transaction["transaction_date"].as_str().unwrap_or_default())
        .collect();
    let mut sorted = dates.clone();
    sorted.sort_unstable_by(|a, b| b.cmp(a));
    assert_eq!(dates, sorted);
    assert_eq!(body["transactions"][0]["amount"].as_i64().map(i64::signum), Some(-1));

    Ok(())
}

#[laravel::test(app = configured)]
async fn it_leaves_estimates_out_of_the_transaction_count(app: Application) -> laravel::Result<()> {
    let setup = onboarding_user().await?;
    seed_transactions(&setup, 0).await?;
    let label = create!(Label::factory().estimate() { user_id: setup.user.id }).await?;
    for _ in 0..4 {
        let estimate = create!(Transaction::factory() { user_id: setup.user.id, account_id: setup.account.id }).await?;
        estimate.attach_labels([label.id]).await?;
    }

    app.get("/ai/rule-suggestions")
        .acting_as(&setup.user)
        .await
        .assert_ok()
        .assert_json(json!({
            "transaction_count": 6,
            "estimate_count": 4,
            "min_transactions": 50,
            "eligible": false,
            "auto_select_confidence": 0.6,
            "run": null,
            "suggestions": [],
        }));

    Ok(())
}
