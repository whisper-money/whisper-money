//! Archived labels can't be added but stay where they are: the MCP tools and the automation rules
//! (`ArchivedLabelsTest.php`).

use app::enums::CategoryType;
use app::models::{Account, AutomationRule, Category, Label, Transaction, User};
use app::services::automation_rules::AutomationRuleService;
use app::services::automation_rules::applier::{apply_rule_actions_to_transactions, loaded};
use laravel::model::{ModelList, create, update};
use laravel::queue::{self, QueueFake};
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

use crate::mcp::{call_with, text};

struct Books {
    user: User,
    account: Account,
    archived: Label,
    active: Label,
    _queue: QueueFake,
}

async fn books() -> laravel::Result<Books> {
    let queue = queue::fake();
    let user = create!(User::factory().onboarded() { currency_code: "EUR" }).await?;
    let account = create!(Account::factory() { user_id: user.id, currency_code: "EUR" }).await?;
    let archived = create!(Label::factory().archived() { user_id: user.id, name: "Old trip" }).await?;
    let active = create!(Label::factory() { user_id: user.id, name: "Groceries" }).await?;

    Ok(Books {
        user,
        account,
        archived,
        active,
        _queue: queue,
    })
}

async fn transaction(books: &Books, description: &str, amount: i64) -> laravel::Result<Transaction> {
    create!(Transaction::factory() {
        user_id: books.user.id,
        account_id: books.account.id,
        category_id: None::<Uuid>,
        description,
        amount,
        currency_code: "EUR",
    })
    .await
}

async fn rule(books: &Books, labels: &[&Label]) -> laravel::Result<AutomationRule> {
    let mut rule = create!(AutomationRule::factory() {
        user_id: books.user.id,
        rules_json: json!({ "in": ["hotel", { "var": "description" }] }),
        action_category_id: None::<Uuid>,
    })
    .await?;
    rule.sync_labels(&labels.iter().map(|label| label.id).collect::<Vec<_>>())
        .await?;

    Ok(rule)
}

async fn rule_label_ids(rule: &AutomationRule) -> laravel::Result<Vec<Uuid>> {
    rule.labels().pluck(Label::id).await
}

async fn call(app: &Application, books: &Books, tool: &str, arguments: Value) -> laravel::Result<Value> {
    call_with(
        app,
        &books.user,
        &["mcp:read", "mcp:write"],
        json!({ "name": tool, "arguments": arguments }),
    )
    .await
}

async fn is_refused(app: &Application, books: &Books, tool: &str, arguments: Value) -> laravel::Result<()> {
    let result = call(app, books, tool, arguments).await?;
    assert_eq!(result["isError"], true, "{result}");
    assert!(text(&result).contains("is archived"), "{result}");

    Ok(())
}

async fn is_accepted(app: &Application, books: &Books, tool: &str, arguments: Value) -> laravel::Result<()> {
    let result = call(app, books, tool, arguments).await?;
    assert_eq!(result["isError"], false, "{result}");

    Ok(())
}

#[laravel::test]
async fn label_transaction_refuses_to_add_an_archived_label_keeps_one_already_there_and_removes_it(
    app: Application,
) -> laravel::Result<()> {
    let books = books().await?;
    let transaction = transaction(&books, "Dinner", -1_000).await?;
    let add = json!({ "transaction_id": transaction.id, "add_label_ids": [books.archived.id] });

    is_refused(&app, &books, "label_transaction", add.clone()).await?;
    assert!(transaction.label_ids().await?.is_empty());

    transaction.attach_labels([books.archived.id]).await?;
    is_accepted(&app, &books, "label_transaction", add).await?;
    assert_eq!(transaction.label_ids().await?, [books.archived.id]);

    let remove = json!({ "transaction_id": transaction.id, "remove_label_ids": [books.archived.id] });
    is_accepted(&app, &books, "label_transaction", remove).await?;
    assert!(transaction.label_ids().await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn create_transaction_refuses_an_archived_label(app: Application) -> laravel::Result<()> {
    let books = books().await?;

    is_refused(
        &app,
        &books,
        "create_transaction",
        json!({
            "account_id": books.account.id,
            "description": "Hotel",
            "amount": -5_000,
            "transaction_date": "2026-11-10",
            "label_ids": [books.archived.id],
        }),
    )
    .await?;

    let hotels = Transaction::query()
        .filter(Transaction::description.eq("Hotel"))
        .count()
        .await?;
    assert_eq!(hotels, 0);

    Ok(())
}

#[laravel::test]
async fn split_transaction_refuses_an_archived_label_unless_the_original_carries_it(
    app: Application,
) -> laravel::Result<()> {
    let books = books().await?;
    let original = transaction(&books, "Dinner", -3_000).await?;
    let split = json!({
        "transaction_id": original.id,
        "splits": [{ "amount": -1_000, "label_ids": [books.archived.id] }, { "amount": -2_000 }],
    });

    is_refused(&app, &books, "split_transaction", split.clone()).await?;

    original.attach_labels([books.archived.id]).await?;
    is_accepted(&app, &books, "split_transaction", split).await
}

/// Runs the user's rules over the transaction and returns the labels it ends up with.
async fn labels_after_the_rules(mut transaction: Transaction) -> laravel::Result<Vec<Uuid>> {
    AutomationRuleService::default()
        .apply_rules(&mut transaction, true)
        .await?;

    transaction.label_ids().await
}

#[laravel::test]
async fn a_new_transaction_running_the_rules_skips_archived_labels(_app: Application) -> laravel::Result<()> {
    let books = books().await?;
    rule(&books, &[&books.archived, &books.active]).await?;
    let hotel = transaction(&books, "Hotel Ritz", -1_000).await?;

    assert_eq!(labels_after_the_rules(hotel).await?, [books.active.id]);

    Ok(())
}

#[laravel::test]
async fn a_rule_applied_in_bulk_skips_archived_labels_and_still_applies_the_rest(
    _app: Application,
) -> laravel::Result<()> {
    let books = books().await?;
    let category = create!(Category::factory() { user_id: books.user.id, r#type: CategoryType::Expense }).await?;
    let mut rule = rule(&books, &[&books.archived, &books.active]).await?;
    update!(rule {
        action_category_id: Some(category.id)
    })
    .await?;
    let transaction = transaction(&books, "Dinner", -1_000).await?;

    apply_rule_actions_to_transactions(std::slice::from_ref(&transaction), &loaded(rule).await?, false).await?;

    let transaction = Transaction::find_or_fail(transaction.id).await?;
    assert_eq!(transaction.category_id, Some(category.id));
    assert_eq!(transaction.label_ids().await?, [books.active.id]);

    Ok(())
}

#[laravel::test]
async fn a_label_only_rule_whose_labels_are_all_archived_has_nothing_to_add(_app: Application) -> laravel::Result<()> {
    let books = books().await?;
    let rule = loaded(rule(&books, &[&books.archived]).await?).await?;
    let mut transaction = transaction(&books, "Dinner", -1_000).await?;
    std::slice::from_mut(&mut transaction).load(Transaction::labels).await?;

    assert!(rule.skips_for_only_uncategorized(&transaction));

    Ok(())
}

#[laravel::test]
async fn the_rule_tools_refuse_to_add_an_archived_label_but_keep_one_the_rule_has(
    app: Application,
) -> laravel::Result<()> {
    let books = books().await?;
    is_refused(
        &app,
        &books,
        "create_automation_rule",
        json!({
            "title": "Trips",
            "priority": 1,
            "rules_json": { "in": ["hotel", { "var": "description" }] },
            "action_label_ids": [books.archived.id],
        }),
    )
    .await?;

    let mut rule = rule(&books, &[&books.active]).await?;
    is_refused(
        &app,
        &books,
        "update_automation_rule",
        json!({ "automation_rule_id": rule.id, "action_label_ids": [books.active.id, books.archived.id] }),
    )
    .await?;
    assert_eq!(rule_label_ids(&rule).await?, [books.active.id]);

    rule.sync_labels(&[books.active.id, books.archived.id]).await?;
    is_accepted(
        &app,
        &books,
        "update_automation_rule",
        json!({ "automation_rule_id": rule.id, "action_label_ids": [books.archived.id] }),
    )
    .await?;
    assert_eq!(rule_label_ids(&rule).await?, [books.archived.id]);

    Ok(())
}
