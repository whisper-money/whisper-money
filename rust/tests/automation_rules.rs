//! `AutomationRuleService` and the `ApplyAutomationRules` listener, ported from
//! `tests/Feature/AutomationRuleEvaluationTest.php` and `RuleEngineParityTest.php`.

use app::enums::CategorySource;
use app::events::{TransactionCreated, TransactionUpdated};
use app::models::{Account, AutomationRule, Bank, Category, Label, Transaction, User};
use app::services::automation_rules::{AutomationRuleService, Rule};
use laravel::event;
use laravel::model::create;
use laravel::numeric::Decimal;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

struct Books {
    user: User,
    account: Account,
    category: Category,
}

async fn books() -> laravel::Result<Books> {
    let user = User::factory().onboarded().create().await?;
    let bank = create!(Bank::factory() { name: "Test Bank", user_id: user.id }).await?;
    let account = create!(Account::factory() {
        user_id: user.id,
        bank_id: Some(bank.id),
        name: "Checking Account",
    })
    .await?;
    let category = create!(Category::factory() { user_id: user.id }).await?;

    Ok(Books {
        user,
        account,
        category,
    })
}

async fn rule(
    books: &Books,
    priority: i32,
    conditions: Value,
    category: Option<Uuid>,
) -> laravel::Result<AutomationRule> {
    create!(AutomationRule::factory() {
        user_id: books.user.id,
        priority,
        rules_json: conditions,
        action_category_id: category,
    })
    .await
}

async fn transaction(books: &Books, description: &str, amount: i64) -> laravel::Result<Transaction> {
    create!(Transaction::factory().enable_banking() {
        user_id: books.user.id,
        account_id: books.account.id,
        description,
        amount,
        currency_code: "EUR",
        category_id: None::<Uuid>,
        creditor_name: None::<String>,
        debtor_name: None::<String>,
        notes: None::<String>,
    })
    .await
}

async fn fresh(transaction: &Transaction) -> laravel::Result<Transaction> {
    let mut fresh = Transaction::query()
        .filter(Transaction::id.eq(transaction.id))
        .first()
        .await?
        .expect("the transaction is still there");
    std::slice::from_mut(&mut fresh).load(Transaction::labels).await?;

    Ok(fresh)
}

async fn apply(transaction: &Transaction) -> laravel::Result<Transaction> {
    let mut transaction = transaction.clone();
    AutomationRuleService::default()
        .apply_rules(&mut transaction, true)
        .await?;

    fresh(&transaction).await
}

#[laravel::test]
async fn assigns_the_rule_category_when_the_rule_matches_the_transaction(_app: Application) -> laravel::Result<()> {
    let cases = [
        (
            json!({ "in": ["grocery", { "var": "description" }] }),
            json!({ "description": "Grocery Store Purchase", "amount": -5000 }),
        ),
        (
            json!({ "in": ["amazon", { "var": "creditor_name" }] }),
            json!({ "description": "Card payment", "creditor_name": "Amazon EU", "amount": -5000 }),
        ),
        (
            json!({ "in": ["payroll", { "var": "debtor_name" }] }),
            json!({ "description": "Incoming transfer", "debtor_name": "Payroll GmbH", "amount": 500_000 }),
        ),
        (
            json!({ "!": { "in": ["amazon", { "var": "creditor_name" }] } }),
            json!({ "description": "Card payment", "amount": -2000 }),
        ),
        (
            json!({ "in": ["GROCERY", { "var": "description" }] }),
            json!({ "description": "grocery store", "amount": -3000 }),
        ),
        (
            json!({ "==": [{ "var": "bank_name" }, "test bank"] }),
            json!({ "description": "Some Payment", "amount": -1000 }),
        ),
        (
            json!({ ">": [{ "var": "amount" }, 50] }),
            json!({ "description": "Salary", "amount": 10_000 }),
        ),
        (
            json!({ "and": [{ "in": ["grocery", { "var": "description" }] }, { "<": [{ "var": "amount" }, 0] }] }),
            json!({ "description": "Grocery Store", "amount": -5000 }),
        ),
        (
            json!({ "==": [{ "var": "description" }, "salary payment"] }),
            json!({ "description": "Salary Payment", "amount": 100_000 }),
        ),
        (
            json!({ "in": ["grocery store", { "var": "description" }] }),
            json!({ "description": "  Grocery   Store  Purchase  ", "amount": -5000 }),
        ),
    ];

    for (conditions, attributes) in cases {
        let books = books().await?;
        rule(&books, 1, conditions.clone(), Some(books.category.id)).await?;
        let mut row = transaction(
            &books,
            attributes["description"].as_str().unwrap_or_default(),
            attributes["amount"].as_i64().unwrap_or_default(),
        )
        .await?;
        row.creditor_name = attributes["creditor_name"].as_str().map(str::to_owned);
        row.debtor_name = attributes["debtor_name"].as_str().map(str::to_owned);

        assert_eq!(apply(&row).await?.category_id, Some(books.category.id), "{conditions}");
    }

    Ok(())
}

#[laravel::test]
async fn leaves_the_transaction_uncategorized_when_the_rule_does_not_match_it(
    _app: Application,
) -> laravel::Result<()> {
    let cases = [
        (
            json!({ "!=": [{ "var": "description" }, "salary payment"] }),
            "Salary Payment",
            100_000,
        ),
        (json!({ ">": [{ "var": "amount" }, 200] }), "Small purchase", 5000),
        (
            json!({ "and": [{ "in": ["grocery", { "var": "description" }] }, { ">": [{ "var": "amount" }, 0] }] }),
            "Grocery Store",
            -5000,
        ),
    ];

    for (conditions, description, amount) in cases {
        let books = books().await?;
        rule(&books, 1, conditions.clone(), Some(books.category.id)).await?;
        let row = transaction(&books, description, amount).await?;

        assert_eq!(apply(&row).await?.category_id, None, "{conditions}");
    }

    Ok(())
}

#[laravel::test]
async fn matches_an_exception_rule_that_excludes_a_second_token(_app: Application) -> laravel::Result<()> {
    let books = books().await?;
    let conditions = json!({ "and": [
        { "in": ["keyword", { "var": "description" }] },
        { "!": { "in": ["visa card", { "var": "description" }] } },
    ] });
    rule(&books, 1, conditions, Some(books.category.id)).await?;
    let matching = transaction(&books, "Keyword Purchase", -4000).await?;
    let excluded = transaction(&books, "Keyword Purchase Visa Card", -4000).await?;

    assert_eq!(apply(&matching).await?.category_id, Some(books.category.id));
    assert_eq!(apply(&excluded).await?.category_id, None);

    Ok(())
}

#[laravel::test]
async fn assigns_the_category_the_labels_and_the_provenance(_app: Application) -> laravel::Result<()> {
    let books = books().await?;
    let label = create!(Label::factory() { user_id: books.user.id }).await?;
    let mut coffee = rule(
        &books,
        1,
        json!({ "in": ["coffee", { "var": "description" }] }),
        Some(books.category.id),
    )
    .await?;
    coffee.sync_labels(&[label.id]).await?;
    let row = transaction(&books, "Coffee Shop Downtown", -450).await?;

    let applied = apply(&row).await?;

    assert_eq!(applied.category_id, Some(books.category.id));
    assert_eq!(applied.category_source, Some(CategorySource::Rule));
    assert_eq!(applied.categorized_by_rule_id, Some(coffee.id));
    assert_eq!(applied.label_ids().await?, vec![label.id]);

    Ok(())
}

/// Known gap: the confidence of an AI guess too unsure to be applied outlives the rule's category.
#[laravel::test]
async fn a_rule_leaves_the_confidence_of_an_earlier_ai_guess(_app: Application) -> laravel::Result<()> {
    let books = books().await?;
    let coffee = rule(
        &books,
        1,
        json!({ "in": ["coffee", { "var": "description" }] }),
        Some(books.category.id),
    )
    .await?;
    let mut row = transaction(&books, "Coffee Shop Downtown", -450).await?;
    let confidence = Some("0.4".parse::<Decimal>()?);
    row.update().ai_confidence(confidence.clone()).await?;

    let applied = apply(&row).await?;

    assert_eq!(applied.category_source, Some(CategorySource::Rule));
    assert_eq!(applied.categorized_by_rule_id, Some(coffee.id));
    assert_eq!(applied.ai_confidence, confidence);

    Ok(())
}

#[laravel::test]
async fn assigns_labels_when_a_labels_only_rule_matches(_app: Application) -> laravel::Result<()> {
    let books = books().await?;
    let label = create!(Label::factory() { user_id: books.user.id }).await?;
    let mut grocery = rule(&books, 1, json!({ "in": ["grocery", { "var": "description" }] }), None).await?;
    grocery.sync_labels(&[label.id]).await?;
    let row = transaction(&books, "Grocery Store", -2000).await?;

    let applied = apply(&row).await?;

    assert_eq!(applied.label_ids().await?, vec![label.id]);
    assert_eq!(applied.category_id, None);

    Ok(())
}

#[laravel::test]
async fn uses_first_match_wins_with_priority_ordering(_app: Application) -> laravel::Result<()> {
    let books = books().await?;
    let first = create!(Category::factory() { user_id: books.user.id }).await?;
    let later = create!(Category::factory() { user_id: books.user.id }).await?;
    rule(
        &books,
        10,
        json!({ "in": ["store", { "var": "description" }] }),
        Some(later.id),
    )
    .await?;
    rule(
        &books,
        1,
        json!({ "in": ["store", { "var": "description" }] }),
        Some(first.id),
    )
    .await?;
    let row = transaction(&books, "Electronics Store", -10_000).await?;

    assert_eq!(apply(&row).await?.category_id, Some(first.id));

    Ok(())
}

#[laravel::test]
async fn does_not_apply_rules_from_other_users(_app: Application) -> laravel::Result<()> {
    let other = books().await?;
    let books = books().await?;
    rule(
        &other,
        1,
        json!({ "in": ["grocery", { "var": "description" }] }),
        Some(other.category.id),
    )
    .await?;
    let row = transaction(&books, "Grocery Store", -5000).await?;

    assert_eq!(apply(&row).await?.category_id, None);

    Ok(())
}

#[laravel::test]
async fn does_not_fire_transaction_updated_when_applying_a_category(_app: Application) -> laravel::Result<()> {
    let books = books().await?;
    rule(
        &books,
        1,
        json!({ "in": ["grocery", { "var": "description" }] }),
        Some(books.category.id),
    )
    .await?;
    let row = transaction(&books, "Grocery Store", -5000).await?;
    let events = event::fake();

    assert_eq!(apply(&row).await?.category_id, Some(books.category.id));
    events.assert_not_dispatched::<TransactionUpdated>();

    Ok(())
}

#[laravel::test]
async fn applies_automation_rules_through_the_transaction_created_listener(_app: Application) -> laravel::Result<()> {
    let books = books().await?;
    rule(
        &books,
        1,
        json!({ "in": ["grocery", { "var": "description" }] }),
        Some(books.category.id),
    )
    .await?;
    let row = transaction(&books, "Grocery Store", -5000).await?;

    TransactionCreated {
        transaction: row.clone(),
    }
    .dispatch()
    .await?;

    assert_eq!(fresh(&row).await?.category_id, Some(books.category.id));

    Ok(())
}

#[laravel::test]
async fn leaves_a_category_the_user_set_at_creation_time_alone(_app: Application) -> laravel::Result<()> {
    let books = books().await?;
    let rule_category = create!(Category::factory() { user_id: books.user.id }).await?;
    let label = create!(Label::factory() { user_id: books.user.id }).await?;
    let mut grocery = rule(
        &books,
        1,
        json!({ "in": ["grocery", { "var": "description" }] }),
        Some(rule_category.id),
    )
    .await?;
    grocery.sync_labels(&[label.id]).await?;
    let row = create!(Transaction::factory().enable_banking() {
        user_id: books.user.id,
        account_id: books.account.id,
        description: "Grocery Store",
        amount: -5000_i64,
        category_id: Some(books.category.id),
        category_source: Some(CategorySource::Manual),
    })
    .await?;

    TransactionCreated {
        transaction: row.clone(),
    }
    .dispatch()
    .await?;

    let fresh = fresh(&row).await?;
    assert_eq!(fresh.category_id, Some(books.category.id));
    assert_eq!(fresh.category_source, Some(CategorySource::Manual));
    assert_eq!(fresh.categorized_by_rule_id, None);
    assert!(fresh.label_ids().await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn evaluates_the_shared_parity_fixtures_the_same_way_the_client_engine_does(
    _app: Application,
) -> laravel::Result<()> {
    let fixtures: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../tests/Fixtures/rule-engine-parity.json"
    ))?)?;
    let books = books().await?;

    for fixture in fixtures {
        let sent = &fixture["transaction"];
        let mut row = transaction(&books, sent["description"].as_str().unwrap_or_default(), 0).await?;
        row.amount = (sent["amount"].as_f64().unwrap_or_default() * 100.0).round() as i64;
        row.creditor_name = sent["creditor_name"].as_str().map(str::to_owned);
        row.debtor_name = sent["debtor_name"].as_str().map(str::to_owned);
        row.notes = sent["notes"].as_str().map(str::to_owned);
        let rule = Rule::new(rule(&books, 1, fixture["rule"].clone(), None).await?);

        assert_eq!(
            Value::Bool(rule.matches(&row)),
            fixture["expected"],
            "{}",
            fixture["name"]
        );
    }

    Ok(())
}
