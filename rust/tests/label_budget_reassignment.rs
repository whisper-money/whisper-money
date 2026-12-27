//! Every way of labelling or recategorizing a transaction moves it between budgets
//! (`LabelBudgetReassignmentTest.php`).

use app::enums::CategoryType;
use app::jobs::{ReEvaluateTransactionRulesJob, ReassignTransactionsToBudgets};
use app::models::{
    Account, AutomationRule, Budget, BudgetPeriod, BudgetTransaction, Category, Label, Transaction, User,
};
use app::services::automation_rules::AutomationRuleService;
use app::services::automation_rules::applier::{apply_rule_actions_to_transactions, loaded};
use laravel::model::{create, update};
use laravel::queue;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::date;
use serde_json::json;

use crate::mcp::call_with;
use crate::support::QueryLog;

/// An expense in the catch-all budget, as its label budget doesn't take it in yet.
struct Books {
    user: User,
    label: Label,
    transaction: Transaction,
    catch_all: BudgetPeriod,
    labelled: BudgetPeriod,
}

async fn books(app: &Application) -> laravel::Result<Books> {
    app.travel_to("2026-10-15T12:00:00Z".parse::<Timestamp>()?);
    let user = create!(User::factory().onboarded() { currency_code: "EUR" }).await?;
    let label = create!(Label::factory() { user_id: user.id, name: "Miami 26" }).await?;
    let absorbing = create!(Budget::factory().catch_all() { user_id: user.id }).await?;
    let by_label = create!(Budget::factory() { user_id: user.id }).await?;
    by_label.labels().attach(label.id).await?;
    let (catch_all, labelled) = (period(&absorbing).await?, period(&by_label).await?);
    let account = create!(Account::factory() { user_id: user.id, currency_code: "EUR" }).await?;
    let category = expense_category(&user).await?;
    let transaction = expense(&account, &category).await?;
    let books = Books {
        user,
        label,
        transaction,
        catch_all,
        labelled,
    };
    reassign(&[books.transaction.id]).await?;
    assert_eq!(budgets_of(&books.transaction).await?, [books.catch_all.id]);

    Ok(books)
}

async fn period(budget: &Budget) -> laravel::Result<BudgetPeriod> {
    create!(BudgetPeriod::factory() {
        budget_id: budget.id,
        start_date: date(2026, 9, 15),
        end_date: date(2026, 11, 14),
    })
    .await
}

async fn expense_category(user: &User) -> laravel::Result<Category> {
    create!(Category::factory() { user_id: user.id, r#type: CategoryType::Expense }).await
}

async fn expense(account: &Account, category: &Category) -> laravel::Result<Transaction> {
    create!(Transaction::factory() {
        user_id: account.user_id,
        account_id: account.id,
        category_id: Some(category.id),
        description: "Hotel Miami",
        transaction_date: date(2026, 10, 15),
        amount: -1_000_i64,
        currency_code: "EUR",
    })
    .await
}

async fn reassign(transaction_ids: &[Uuid]) -> laravel::Result<()> {
    ReassignTransactionsToBudgets {
        transaction_ids: transaction_ids.to_vec(),
        notify: false,
    }
    .dispatch()
    .await?;

    Ok(())
}

async fn budgets_of(transaction: &Transaction) -> laravel::Result<Vec<Uuid>> {
    BudgetTransaction::query()
        .filter(BudgetTransaction::transaction_id.eq(transaction.id))
        .pluck(BudgetTransaction::budget_period_id)
        .await
}

async fn hotel_rule(user: &User, category: Option<Uuid>) -> laravel::Result<AutomationRule> {
    create!(AutomationRule::factory() {
        user_id: user.id,
        priority: 1,
        rules_json: json!({ "in": ["hotel", { "var": "description" }] }),
        action_category_id: category,
    })
    .await
}

async fn label_rule(books: &Books) -> laravel::Result<AutomationRule> {
    let mut rule = hotel_rule(&books.user, None).await?;
    rule.sync_labels(&[books.label.id]).await?;

    Ok(rule)
}

/// Applies the rule to the transaction the way the settings screen does, in bulk.
async fn apply_in_bulk(books: &Books, rule: AutomationRule) -> laravel::Result<()> {
    let transactions = Transaction::query()
        .filter(Transaction::id.eq(books.transaction.id))
        .with(Transaction::labels)
        .get()
        .await?;
    apply_rule_actions_to_transactions(&transactions, &loaded(rule).await?, false).await?;

    Ok(())
}

#[laravel::test]
async fn a_rule_labelling_a_single_transaction_moves_it_into_the_label_budget(app: Application) -> laravel::Result<()> {
    let mut books = books(&app).await?;
    label_rule(&books).await?;

    AutomationRuleService::default()
        .apply_rules(&mut books.transaction, true)
        .await?;

    assert_eq!(budgets_of(&books.transaction).await?, [books.labelled.id]);

    Ok(())
}

#[laravel::test]
async fn applying_a_rule_in_bulk_moves_every_labelled_transaction_into_the_label_budget(
    app: Application,
) -> laravel::Result<()> {
    let books = books(&app).await?;
    let rule = label_rule(&books).await?;

    apply_in_bulk(&books, rule).await?;

    assert_eq!(budgets_of(&books.transaction).await?, [books.labelled.id]);

    Ok(())
}

#[laravel::test]
async fn the_bulk_apply_reassigns_transactions_whose_category_it_mass_updated(app: Application) -> laravel::Result<()> {
    let books = books(&app).await?;
    let tracked = expense_category(&books.user).await?;
    let budget = create!(Budget::factory() { user_id: books.user.id }).await?;
    budget.categories().attach(tracked.id).await?;
    let by_category = period(&budget).await?;
    let rule = hotel_rule(&books.user, Some(tracked.id)).await?;

    apply_in_bulk(&books, rule).await?;

    assert_eq!(budgets_of(&books.transaction).await?, [by_category.id]);

    Ok(())
}

#[laravel::test]
async fn re_evaluating_the_rules_over_the_whole_history_queues_one_silent_job_per_chunk(
    app: Application,
) -> laravel::Result<()> {
    let books = books(&app).await?;
    label_rule(&books).await?;
    let queue = queue::fake();

    app.job(ReEvaluateTransactionRulesJob {
        user: books.user.clone(),
        job_id: "job-1".to_owned(),
        transaction_ids: None,
        filters: None,
    })
    .await
    .assert_succeeded();

    queue.assert_pushed_times::<ReassignTransactionsToBudgets>(1);
    queue.assert_pushed_where::<ReassignTransactionsToBudgets>(|job| {
        !job.notify && job.transaction_ids == [books.transaction.id]
    });

    Ok(())
}

#[laravel::test]
async fn the_mcp_tool_reassigns_the_transaction_when_it_attaches_and_when_it_removes_a_label(
    app: Application,
) -> laravel::Result<()> {
    let books = books(&app).await?;

    for (change, expected) in [
        ("add_label_ids", books.labelled.id),
        ("remove_label_ids", books.catch_all.id),
    ] {
        let result = call_with(
            &app,
            &books.user,
            &["mcp:read", "mcp:write"],
            json!({
                "name": "label_transaction",
                "arguments": { "transaction_id": books.transaction.id, change: [books.label.id] },
            }),
        )
        .await?;

        assert_eq!(result["isError"], false, "{change}: {result}");
        assert_eq!(budgets_of(&books.transaction).await?, [expected], "{change}");
    }

    Ok(())
}

/// Reassigns five expenses only the catch-all takes in, and returns the queries it ran.
async fn queries_of_a_chunk(app: &Application) -> laravel::Result<Vec<String>> {
    let books = books(app).await?;
    let account = create!(Account::factory() { user_id: books.user.id, currency_code: "EUR" }).await?;
    let category = expense_category(&books.user).await?;
    let mut transactions = Vec::new();
    for _ in 0..5 {
        transactions.push(expense(&account, &category).await?);
    }
    let ids: Vec<Uuid> = transactions.iter().map(|transaction| transaction.id).collect();

    let queries = QueryLog::start();
    reassign(&ids).await?;
    let queries = queries.take();

    for transaction in &transactions {
        assert_eq!(budgets_of(transaction).await?, [books.catch_all.id]);
    }

    Ok(queries)
}

/// The queries loading rows of `table` by id.
fn loads_of(queries: &[String], table: &str) -> usize {
    queries
        .iter()
        .map(|sql| sql.replace('`', "").to_lowercase())
        .filter(|sql| sql.contains(&format!("from {table} ")) && sql.contains(&format!(" {table}.id in (")))
        .count()
}

#[laravel::test]
async fn it_loads_each_chunks_accounts_in_one_query_instead_of_one_per_transaction(
    app: Application,
) -> laravel::Result<()> {
    let queries = queries_of_a_chunk(&app).await?;

    assert_eq!(loads_of(&queries, "accounts"), 1, "{queries:#?}");

    Ok(())
}

#[laravel::test]
async fn it_loads_each_chunks_categories_in_one_query_instead_of_one_per_transaction(
    app: Application,
) -> laravel::Result<()> {
    let queries = queries_of_a_chunk(&app).await?;

    assert_eq!(loads_of(&queries, "categories"), 1, "{queries:#?}");

    Ok(())
}

#[laravel::test]
async fn it_keeps_a_transaction_whose_category_was_soft_deleted_out_of_the_catch_all(
    app: Application,
) -> laravel::Result<()> {
    let books = books(&app).await?;
    let category_id = books.transaction.category_id.expect("a category");
    update!(Category::query().filter(Category::id.eq(category_id)) {
        deleted_at: Some(laravel::now().timestamp())
    })
    .await?;

    reassign(&[books.transaction.id]).await?;

    assert_eq!(budgets_of(&books.transaction).await?, Vec::<Uuid>::new());

    Ok(())
}
