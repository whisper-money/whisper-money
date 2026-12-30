//! The jobs that apply one automation rule or evaluate them all again, and the settings page's
//! apply.

use app::enums::CategorySource;
use app::jobs::{
    ApplySingleAutomationRuleJob, Progress, ProgressStatus, ReEvaluateTransactionRulesJob,
    ReassignTransactionsToBudgets, fail_progress,
};
use app::models::{Account, AutomationRule, Bank, Category, Label, Transaction, User};
use app::services::automation_rules::applier::{apply_rule_actions_to_transactions, loaded};
use laravel::model::create;
use laravel::numeric::Decimal;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

use crate::support::QueryLog;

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

async fn progress(user: &User, job_id: &str) -> Progress {
    Progress::get(&ReEvaluateTransactionRulesJob::cache_key(user.id, job_id))
        .await
        .expect("the job reported its progress")
}

#[laravel::test]
async fn the_re_evaluation_job_applies_rules_and_tracks_progress(app: Application) -> laravel::Result<()> {
    let books = books().await?;
    let matching = transaction(&books, "Grocery Store", -5000).await?;
    let other = transaction(&books, "Coffee Shop", -500).await?;
    rule(
        &books,
        1,
        json!({ "in": ["grocery", { "var": "description" }] }),
        Some(books.category.id),
    )
    .await?;

    app.job(ReEvaluateTransactionRulesJob {
        user: books.user.clone(),
        job_id: "job-1".to_owned(),
        transaction_ids: None,
        filters: None,
    })
    .await
    .assert_succeeded();

    assert_eq!(fresh(&matching).await?.category_id, Some(books.category.id));
    assert_eq!(fresh(&other).await?.category_id, None);
    let progress = progress(&books.user, "job-1").await;
    assert_eq!(
        (progress.status, progress.processed, progress.updated),
        (ProgressStatus::Done, 2, 1)
    );

    Ok(())
}

#[laravel::test]
async fn the_re_evaluation_job_only_processes_the_ticked_transactions(app: Application) -> laravel::Result<()> {
    let books = books().await?;
    let ticked = transaction(&books, "Grocery Store", -5000).await?;
    let left = transaction(&books, "Grocery Supermarket", -3000).await?;
    rule(
        &books,
        1,
        json!({ "in": ["grocery", { "var": "description" }] }),
        Some(books.category.id),
    )
    .await?;

    app.job(ReEvaluateTransactionRulesJob {
        user: books.user.clone(),
        job_id: "job-2".to_owned(),
        transaction_ids: Some(vec![ticked.id]),
        filters: None,
    })
    .await
    .assert_succeeded();

    assert_eq!(fresh(&ticked).await?.category_id, Some(books.category.id));
    assert_eq!(fresh(&left).await?.category_id, None);
    assert_eq!(progress(&books.user, "job-2").await.processed, 1);

    Ok(())
}

#[laravel::test]
async fn the_re_evaluation_job_applies_rules_to_the_filtered_transactions(app: Application) -> laravel::Result<()> {
    let books = books().await?;
    let inside = transaction(&books, "Grocery Store", -5000).await?;
    let outside = transaction(&books, "Grocery Supermarket", -3000).await?;
    let categorized = transaction(&books, "Grocery Market", -2000).await?;
    let own_category = create!(Category::factory() { user_id: books.user.id }).await?;
    Transaction::query()
        .filter(Transaction::id.eq(categorized.id))
        .update()
        .category_id(Some(own_category.id))
        .await?;
    Transaction::query()
        .filter(Transaction::id.is_in(vec![inside.id, categorized.id]))
        .update()
        .transaction_date(laravel::time::civil::date(2024, 6, 15))
        .await?;
    Transaction::query()
        .filter(Transaction::id.eq(outside.id))
        .update()
        .transaction_date(laravel::time::civil::date(2023, 1, 1))
        .await?;
    rule(
        &books,
        1,
        json!({ "in": ["grocery", { "var": "description" }] }),
        Some(books.category.id),
    )
    .await?;

    let filters = json!({
        "category_ids": ["uncategorized"],
        "date_from": "2024-01-01",
        "date_to": "2024-12-31",
    });
    app.job(ReEvaluateTransactionRulesJob {
        user: books.user.clone(),
        job_id: "job-3".to_owned(),
        transaction_ids: None,
        filters: filters.as_object().cloned(),
    })
    .await
    .assert_succeeded();

    assert_eq!(fresh(&inside).await?.category_id, Some(books.category.id));
    assert_eq!(fresh(&outside).await?.category_id, None);
    assert_eq!(fresh(&categorized).await?.category_id, Some(own_category.id));
    let progress = progress(&books.user, "job-3").await;
    assert_eq!(
        (progress.status, progress.processed, progress.updated),
        (ProgressStatus::Done, 1, 1)
    );

    Ok(())
}

#[laravel::test]
async fn bulk_re_evaluation_starts_with_a_pending_progress(app: Application) -> laravel::Result<()> {
    let queue = laravel::queue::fake();
    let books = books().await?;

    let response = app
        .post("/transactions/re-evaluate-rules")
        .acting_as(&books.user)
        .json(json!({ "filters": { "category_ids": ["uncategorized"] } }))
        .await;
    response.assert_status(202);

    let job_id = response.json()["job_id"].as_str().unwrap_or_default().to_owned();
    queue.assert_pushed::<ReEvaluateTransactionRulesJob>();
    assert_eq!(progress(&books.user, &job_id).await.status, ProgressStatus::Pending);

    Ok(())
}

#[laravel::test]
async fn the_re_evaluation_status_reads_the_progress(app: Application) -> laravel::Result<()> {
    let books = books().await?;
    Progress {
        status: ProgressStatus::Processing,
        processed: 10,
        total: 50,
        updated: 3,
        applied: None,
    }
    .put(&ReEvaluateTransactionRulesJob::cache_key(books.user.id, "test-job-id"))
    .await?;

    app.get("/transactions/re-evaluate-rules/status/test-job-id")
        .acting_as(&books.user)
        .await
        .assert_ok()
        .assert_json(json!({ "status": "processing", "processed": 10, "total": 50, "updated": 3 }));

    Ok(())
}

#[laravel::test]
async fn an_apply_job_status_is_only_read_by_its_owner(app: Application) -> laravel::Result<()> {
    let books = books().await?;
    let other = User::factory().onboarded().create().await?;
    Progress {
        status: ProgressStatus::Processing,
        processed: 1,
        total: 4,
        applied: None,
        updated: 0,
    }
    .put(&ApplySingleAutomationRuleJob::cache_key(books.user.id, "apply-job-1"))
    .await?;

    app.get("/settings/automation-rules/apply/status/apply-job-1")
        .acting_as(&books.user)
        .await
        .assert_ok()
        .assert_json_path("status", "processing");
    app.get("/settings/automation-rules/apply/status/apply-job-1")
        .acting_as(&other)
        .await
        .assert_status(404);

    Ok(())
}

#[laravel::test]
async fn applying_a_few_matches_runs_inline_with_one_silent_reassignment(app: Application) -> laravel::Result<()> {
    let queue = laravel::queue::fake();
    let books = books().await?;
    let grocery = rule(
        &books,
        1,
        json!({ "in": ["grocery", { "var": "description" }] }),
        Some(books.category.id),
    )
    .await?;
    for _ in 0..3 {
        transaction(&books, "Grocery Store", -1000).await?;
    }

    app.post(format!("/settings/automation-rules/{}/apply", grocery.id))
        .acting_as(&books.user)
        .json(json!({ "only_uncategorized": true }))
        .await
        .assert_ok()
        .assert_json(json!({ "status": "done", "applied": 3, "updated": 3, "total": 3 }));

    queue.assert_not_pushed::<ApplySingleAutomationRuleJob>();
    queue.assert_pushed_times::<ReassignTransactionsToBudgets>(1);
    queue.assert_pushed_where::<ReassignTransactionsToBudgets>(|job| !job.notify);
    let categorized = Transaction::query()
        .filter(Transaction::user_id.eq(books.user.id))
        .filter(Transaction::category_id.eq(books.category.id))
        .count()
        .await?;
    assert_eq!(categorized, 3);

    Ok(())
}

/// Known gap: the confidence of an AI guess too unsure to be applied outlives the rule's category.
#[laravel::test]
async fn applying_a_rule_in_bulk_leaves_the_confidence_of_an_earlier_ai_guess(app: Application) -> laravel::Result<()> {
    let books = books().await?;
    let grocery = rule(
        &books,
        1,
        json!({ "in": ["grocery", { "var": "description" }] }),
        Some(books.category.id),
    )
    .await?;
    let mut row = transaction(&books, "Grocery Store", -1000).await?;
    let confidence = Some("0.4".parse::<Decimal>()?);
    row.update().ai_confidence(confidence.clone()).await?;

    app.post(format!("/settings/automation-rules/{}/apply", grocery.id))
        .acting_as(&books.user)
        .json(json!({ "only_uncategorized": true }))
        .await
        .assert_ok();

    let applied = fresh(&row).await?;
    assert_eq!(applied.category_id, Some(books.category.id));
    assert_eq!(applied.category_source, Some(CategorySource::Rule));
    assert_eq!(applied.categorized_by_rule_id, Some(grocery.id));
    assert_eq!(applied.ai_confidence, confidence);

    Ok(())
}

#[laravel::test]
async fn a_failed_job_keeps_the_counts_it_reached(_app: Application) -> laravel::Result<()> {
    let key = ReEvaluateTransactionRulesJob::cache_key(Uuid::nil(), "reeval-failed");
    Progress {
        status: ProgressStatus::Processing,
        processed: 4,
        total: 20,
        updated: 2,
        applied: None,
    }
    .put(&key)
    .await?;

    fail_progress(&key, false).await?;

    let failed = Progress::get(&key).await.expect("the progress is kept");
    assert_eq!(
        (failed.status, failed.processed, failed.total, failed.updated),
        (ProgressStatus::Failed, 4, 20, 2)
    );

    Ok(())
}

#[laravel::test]
async fn the_apply_job_applies_the_rule_and_records_done_progress(app: Application) -> laravel::Result<()> {
    let books = books().await?;
    let grocery = rule(
        &books,
        1,
        json!({ "in": ["grocery", { "var": "description" }] }),
        Some(books.category.id),
    )
    .await?;
    let first = transaction(&books, "Grocery Store", -5000).await?;
    let second = transaction(&books, "Grocery Store", -3000).await?;

    app.job(ApplySingleAutomationRuleJob {
        rule: grocery,
        job_id: "apply-run-1".to_owned(),
        transaction_ids: vec![first.id, second.id],
        only_uncategorized: false,
    })
    .await
    .assert_succeeded();

    assert_eq!(fresh(&first).await?.category_id, Some(books.category.id));
    assert_eq!(fresh(&second).await?.category_id, Some(books.category.id));
    let progress = Progress::get(&ApplySingleAutomationRuleJob::cache_key(books.user.id, "apply-run-1"))
        .await
        .expect("the job reported its progress");
    assert_eq!(
        (
            progress.status,
            progress.total,
            progress.processed,
            progress.applied,
            progress.updated
        ),
        (ProgressStatus::Done, 2, 2, Some(2), 2)
    );

    Ok(())
}

#[laravel::test]
async fn a_failed_apply_job_keeps_the_counts_it_reached(_app: Application) -> laravel::Result<()> {
    let key = ApplySingleAutomationRuleJob::cache_key(Uuid::nil(), "apply-failed");
    Progress {
        status: ProgressStatus::Processing,
        processed: 3,
        total: 10,
        applied: Some(3),
        updated: 2,
    }
    .put(&key)
    .await?;

    fail_progress(&key, true).await?;

    let failed = Progress::get(&key).await.expect("the progress is kept");
    assert_eq!(
        (
            failed.status,
            failed.processed,
            failed.total,
            failed.applied,
            failed.updated
        ),
        (ProgressStatus::Failed, 3, 10, Some(3), 2)
    );

    Ok(())
}

#[laravel::test]
async fn applying_re_checks_only_uncategorized_and_skips_newly_categorized_rows(
    _app: Application,
) -> laravel::Result<()> {
    let books = books().await?;
    let grocery = rule(
        &books,
        1,
        json!({ "in": ["grocery", { "var": "description" }] }),
        Some(books.category.id),
    )
    .await?;
    let other_category = create!(Category::factory() { user_id: books.user.id }).await?;
    let now_categorized = transaction(&books, "Grocery Store", -5000).await?;
    let still_uncategorized = transaction(&books, "Grocery Store", -3000).await?;
    Transaction::query()
        .filter(Transaction::id.eq(now_categorized.id))
        .update()
        .category_id(Some(other_category.id))
        .await?;
    let snapshot = Transaction::query()
        .filter(Transaction::id.is_in(vec![now_categorized.id, still_uncategorized.id]))
        .get()
        .await?;

    let changed = apply_rule_actions_to_transactions(&snapshot, &loaded(grocery).await?, true).await?;

    assert_eq!(changed, 1);
    assert_eq!(fresh(&now_categorized).await?.category_id, Some(other_category.id));
    assert_eq!(fresh(&still_uncategorized).await?.category_id, Some(books.category.id));

    Ok(())
}

async fn noted_rule(books: &Books, note: &str, category: Option<Uuid>) -> laravel::Result<AutomationRule> {
    create!(AutomationRule::factory() {
        user_id: books.user.id,
        priority: 1,
        rules_json: json!({ "in": ["grocery", { "var": "description" }] }),
        action_category_id: category,
        action_note: Some(note.to_owned()),
    })
    .await
}

#[laravel::test]
async fn applying_a_rule_writes_its_note_without_undoing_its_category(app: Application) -> laravel::Result<()> {
    let queue = laravel::queue::fake();
    let books = books().await?;
    let noted = noted_rule(&books, "weekly shop", Some(books.category.id)).await?;
    let bare = transaction(&books, "Grocery Store", -1000).await?;
    let annotated = transaction(&books, "Grocery Market", -2000).await?;
    let carrying = transaction(&books, "Grocery Corner", -3000).await?;
    Transaction::query()
        .filter(Transaction::id.eq(annotated.id))
        .update()
        .notes(Some("paid cash".to_owned()))
        .await?;
    Transaction::query()
        .filter(Transaction::id.eq(carrying.id))
        .update()
        .notes(Some("the weekly shop".to_owned()))
        .await?;

    app.post(format!("/settings/automation-rules/{}/apply", noted.id))
        .acting_as(&books.user)
        .json(json!({ "only_uncategorized": false }))
        .await
        .assert_ok()
        .assert_json(json!({ "status": "done", "applied": 3, "updated": 3, "total": 3 }));

    let bare = fresh(&bare).await?;
    assert_eq!(
        (bare.category_id, bare.notes.as_deref()),
        (Some(books.category.id), Some("weekly shop"))
    );
    let annotated = fresh(&annotated).await?;
    assert_eq!(
        (annotated.category_id, annotated.notes.as_deref()),
        (Some(books.category.id), Some("paid cash\nweekly shop"))
    );
    assert_eq!(fresh(&carrying).await?.notes.as_deref(), Some("the weekly shop"));
    queue.assert_pushed_times::<ReassignTransactionsToBudgets>(1);

    Ok(())
}

#[laravel::test]
async fn a_note_only_rule_writes_the_note_and_leaves_the_category(app: Application) -> laravel::Result<()> {
    let books = books().await?;
    let noted = noted_rule(&books, "groceries", None).await?;
    let row = transaction(&books, "Grocery Store", -1000).await?;

    app.job(ApplySingleAutomationRuleJob {
        rule: noted,
        job_id: "note-only".to_owned(),
        transaction_ids: vec![row.id],
        only_uncategorized: false,
    })
    .await
    .assert_succeeded();

    let row = fresh(&row).await?;
    assert_eq!((row.category_id, row.notes.as_deref()), (None, Some("groceries")));

    Ok(())
}

/// How many of the queries read `table` by a list of ids, as an eager load does.
fn eager_loads_of(queries: &[String], table: &str) -> usize {
    queries
        .iter()
        .filter(|sql| sql.contains(&format!("from `{table}`")) && sql.contains(&format!("`{table}`.`id` in")))
        .count()
}

#[laravel::test]
async fn the_matches_preview_loads_accounts_and_banks_once_for_a_description_only_rule(
    app: Application,
) -> laravel::Result<()> {
    let books = books().await?;
    let grocery = rule(
        &books,
        1,
        json!({ "in": ["grocery", { "var": "description" }] }),
        Some(books.category.id),
    )
    .await?;
    // More than one page of the 500 rows the rule reads at a time.
    for _ in 0..501 {
        create!(Transaction::factory().enable_banking() {
            user_id: books.user.id,
            account_id: books.account.id,
            category_id: None::<Uuid>,
            description: "Grocery Store",
            amount: -1_000,
        })
        .quietly()
        .await?;
    }
    let log = QueryLog::start();

    app.get(format!("/settings/automation-rules/{}/matches", grocery.id))
        .acting_as(&books.user)
        .await
        .assert_ok()
        .assert_json_path("total", 501);

    let queries = log.take();
    assert_eq!(eager_loads_of(&queries, "accounts"), 1, "{queries:#?}");
    assert_eq!(eager_loads_of(&queries, "banks"), 1, "{queries:#?}");

    Ok(())
}

#[laravel::test]
async fn applying_a_rule_writes_the_categories_and_the_labels_in_batches(app: Application) -> laravel::Result<()> {
    let queue = laravel::queue::fake();
    let books = books().await?;
    let mut grocery = rule(
        &books,
        1,
        json!({ "in": ["grocery", { "var": "description" }] }),
        Some(books.category.id),
    )
    .await?;
    let label = create!(Label::factory() { user_id: books.user.id }).await?;
    grocery.sync_labels(&[label.id]).await?;
    for _ in 0..5 {
        transaction(&books, "Grocery Store", -1000).await?;
    }
    let log = QueryLog::start();

    app.post(format!("/settings/automation-rules/{}/apply", grocery.id))
        .acting_as(&books.user)
        .json(json!({ "only_uncategorized": true }))
        .await
        .assert_ok()
        .assert_json(json!({ "status": "done", "applied": 5, "updated": 5, "total": 5 }));

    let queries = log.take();
    let updates = queries.iter().filter(|sql| sql.contains("update `transactions` set"));
    assert_eq!(updates.count(), 1, "{queries:#?}");
    let lookups = queries.iter().filter(|sql| {
        sql.contains("from `label_transaction`") && sql.contains("`label_transaction`.`transaction_id` =")
    });
    assert_eq!(lookups.count(), 0, "{queries:#?}");
    queue.assert_not_pushed::<ApplySingleAutomationRuleJob>();
    queue.assert_pushed_times::<ReassignTransactionsToBudgets>(1);
    app.assert_database_count("label_transaction", 5).await;

    Ok(())
}

#[laravel::test]
async fn the_re_evaluation_job_reads_the_rules_once_however_many_transactions(app: Application) -> laravel::Result<()> {
    let books = books().await?;
    // Created before the rule, so creating them applies none.
    for _ in 0..5 {
        transaction(&books, "Grocery Store", -5000).await?;
    }
    rule(
        &books,
        1,
        json!({ "in": ["grocery", { "var": "description" }] }),
        Some(books.category.id),
    )
    .await?;
    let log = QueryLog::start();

    app.job(ReEvaluateTransactionRulesJob {
        user: books.user.clone(),
        job_id: "job-queries".to_owned(),
        transaction_ids: None,
        filters: None,
    })
    .await
    .assert_succeeded();

    let queries = log.take();
    let reads = queries.iter().filter(|sql| sql.contains("automation_rules"));
    assert_eq!(reads.count(), 1, "{queries:#?}");
    assert_eq!(progress(&books.user, "job-queries").await.updated, 5);

    Ok(())
}
