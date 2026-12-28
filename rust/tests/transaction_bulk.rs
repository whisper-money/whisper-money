//! `TransactionController@bulkUpdate` and `Api\TransactionController@bulkUpdate`, including the PHP
//! behaviour the G0 characterization tests pin (`TransactionBulkUpdateApiTest.php`).

use app::enums::CategorySource;
use app::events::TransactionUpdated;
use app::jobs::ReassignTransactionsToBudgets;
use app::models::{Account, AutomationRule, Category, Label, Transaction, User};
use laravel::model::create;
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::date;
use laravel::{event, queue};
use serde_json::json;

async fn row(user: &User, account: &Account) -> laravel::Result<Transaction> {
    create!(Transaction::factory() {
        user_id: user.id,
        account_id: account.id,
        description: "Old description",
        notes: Some("Old notes".to_owned()),
    })
    .await
}

async fn reloaded(transaction: &Transaction) -> laravel::Result<Transaction> {
    Ok(Transaction::query()
        .filter(Transaction::id.eq(transaction.id))
        .first()
        .await?
        .expect("the transaction is still there"))
}

#[laravel::test]
async fn the_ticked_rows_get_the_category_as_a_manual_assignment(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-03-01T10:00:00Z".parse::<Timestamp>()?);
    let user = User::factory().onboarded().create().await?;
    let account = create!(Account::factory() { user_id: user.id }).await?;
    let category = create!(Category::factory() { user_id: user.id }).await?;
    let (first, second) = (row(&user, &account).await?, row(&user, &account).await?);
    let untouched = row(&user, &account).await?;
    let (events, queue) = (event::fake(), queue::fake());
    app.travel_to("2026-03-02T10:00:00Z".parse::<Timestamp>()?);

    app.patch("/transactions/bulk")
        .acting_as(&user)
        .json(json!({ "transaction_ids": [first.id, second.id], "category_id": category.id, "notes": "" }))
        .await
        .assert_ok()
        .assert_json(json!({ "message": "Transactions updated successfully", "count": 2 }));

    for edited in [&first, &second] {
        let edited = reloaded(edited).await?;
        assert_eq!(edited.category_id, Some(category.id));
        assert_eq!(edited.category_source, Some(CategorySource::Manual));
        assert_eq!(edited.notes, None);
        assert_eq!(edited.updated_at, Some("2026-03-02T10:00:00Z".parse()?));
    }
    assert_eq!(reloaded(&untouched).await?.category_id, untouched.category_id);
    // A mass update fires no model event: the budgets are re-derived by the job instead.
    events.assert_not_dispatched::<TransactionUpdated>();
    queue.assert_pushed_where::<ReassignTransactionsToBudgets>(|job| job.transaction_ids.len() == 2 && !job.notify);

    Ok(())
}

#[laravel::test]
async fn a_bulk_category_forgets_how_each_row_was_categorized(app: Application) -> laravel::Result<()> {
    let user = User::factory().onboarded().create().await?;
    let account = create!(Account::factory() { user_id: user.id }).await?;
    let category = create!(Category::factory() { user_id: user.id }).await?;
    let rule = create!(AutomationRule::factory() { user_id: user.id }).await?;
    let mut guessed = row(&user, &account).await?;

    for (sent, source) in [(Some(category.id), Some(CategorySource::Manual)), (None, None)] {
        guessed
            .update()
            .category_source(Some(CategorySource::Rule))
            .ai_confidence(Some("0.9".parse::<Decimal>()?))
            .categorized_by_rule_id(Some(rule.id))
            .await?;

        app.patch("/transactions/bulk")
            .acting_as(&user)
            .json(json!({ "transaction_ids": [guessed.id], "category_id": sent }))
            .await
            .assert_ok();

        guessed = reloaded(&guessed).await?;
        assert_eq!((guessed.category_id, guessed.category_source), (sent, source));
        assert_eq!(guessed.ai_confidence, None);
        assert_eq!(guessed.categorized_by_rule_id, None);
    }

    Ok(())
}

#[laravel::test]
async fn the_filters_select_the_rows_and_labels_replace_each_rows_own(app: Application) -> laravel::Result<()> {
    let user = User::factory().onboarded().create().await?;
    let account = create!(Account::factory() { user_id: user.id }).await?;
    let (old, kept) = (
        create!(Label::factory() { user_id: user.id }).await?,
        create!(Label::factory() { user_id: user.id }).await?,
    );
    let in_range = create!(Transaction::factory() { user_id: user.id, account_id: account.id, transaction_date: date(2026, 1, 15) }).await?;
    let out_of_range = create!(Transaction::factory() { user_id: user.id, account_id: account.id, transaction_date: date(2026, 3, 15) }).await?;
    in_range.sync_labels([old.id]).await?;

    app.patch("/transactions/bulk")
        .acting_as(&user)
        .json(json!({
            "filters": { "date_from": "2026-01-01", "date_to": "2026-01-31", "search_text": "" },
            "label_ids": [kept.id],
        }))
        .await
        .assert_ok()
        .assert_json(json!({ "count": 1 }));

    assert_eq!(in_range.label_ids().await?, [kept.id]);
    assert!(out_of_range.label_ids().await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn an_archived_label_stays_only_when_every_selected_row_has_it(app: Application) -> laravel::Result<()> {
    let user = User::factory().onboarded().create().await?;
    let account = create!(Account::factory() { user_id: user.id }).await?;
    let archived = create!(Label::factory().archived() { user_id: user.id }).await?;
    let (with, without) = (row(&user, &account).await?, row(&user, &account).await?);
    with.sync_labels([archived.id]).await?;

    app.patch("/transactions/bulk")
        .acting_as(&user)
        .json(json!({ "transaction_ids": [with.id, without.id], "label_ids": [archived.id] }))
        .await
        .assert_unprocessable()
        .assert_invalid(&["label_ids.0"]);
    app.patch("/transactions/bulk")
        .acting_as(&user)
        .json(json!({ "transaction_ids": [with.id], "label_ids": [archived.id] }))
        .await
        .assert_ok();

    Ok(())
}

#[laravel::test]
async fn ids_must_all_be_the_users_and_something_must_change(app: Application) -> laravel::Result<()> {
    let user = User::factory().onboarded().create().await?;
    let stranger = User::factory().onboarded().create().await?;
    let account = create!(Account::factory() { user_id: user.id }).await?;
    let theirs = create!(Account::factory() { user_id: stranger.id }).await?;
    let (mine, foreign) = (row(&user, &account).await?, row(&stranger, &theirs).await?);
    let category = create!(Category::factory() { user_id: user.id }).await?;

    app.patch("/transactions/bulk")
        .acting_as(&user)
        .json(json!({ "transaction_ids": [mine.id, foreign.id], "category_id": category.id }))
        .await
        .assert_forbidden()
        .assert_json(json!({ "message": "Some transactions were not found or do not belong to you." }));
    app.patch("/transactions/bulk")
        .acting_as(&user)
        .json(json!({ "transaction_ids": [mine.id] }))
        .await
        .assert_status(400)
        .assert_json(json!({ "message": "No update data provided." }));
    app.patch("/transactions/bulk")
        .acting_as(&user)
        .json(json!({
            "transaction_ids": [],
            "filters": { "cashflow_block": "fixed", "category_ids": ["uncategorized"] },
            "category_id": theirs.id,
        }))
        .await
        .assert_unprocessable()
        .assert_invalid(&[
            "transaction_ids",
            "filters.date_from",
            "filters.date_to",
            "filters.category_ids.0",
            "category_id",
        ]);
    assert_eq!(reloaded(&mine).await?.category_id, mine.category_id);

    Ok(())
}

#[laravel::test]
async fn the_api_rewrites_texts_without_touching_updated_at(app: Application) -> laravel::Result<()> {
    let user = User::factory().onboarded().create().await?;
    let account = create!(Account::factory() { user_id: user.id }).await?;
    let (first, second) = (row(&user, &account).await?, row(&user, &account).await?);

    app.patch("/api/transactions/bulk")
        .acting_as(&user)
        .json(json!({ "transactions": [
            { "id": first.id, "description": "Coffee", "amount": 1 },
            { "id": second.id, "notes": "" },
        ] }))
        .await
        .assert_ok()
        .assert_json(json!({ "message": "Transactions updated successfully." }));

    let (first_after, second_after) = (reloaded(&first).await?, reloaded(&second).await?);
    assert_eq!(
        (
            first_after.description.as_str(),
            first_after.notes.as_deref(),
            first_after.amount
        ),
        ("Coffee", Some("Old notes"), first.amount)
    );
    assert_eq!(first_after.updated_at, first.updated_at);
    assert_eq!(second_after.notes, None);

    Ok(())
}

#[laravel::test]
async fn the_api_keeps_phps_known_bugs(app: Application) -> laravel::Result<()> {
    let user = User::factory().onboarded().create().await?;
    let account = create!(Account::factory() { user_id: user.id }).await?;
    let transaction = row(&user, &account).await?;

    // An item with only its id is an UPDATE with an empty SET.
    app.patch("/api/transactions/bulk")
        .acting_as(&user)
        .json(json!({ "transactions": [{ "id": transaction.id }] }))
        .await
        .assert_status(500);
    // The same row twice reads as someone else's.
    app.patch("/api/transactions/bulk")
        .acting_as(&user)
        .json(json!({ "transactions": [
            { "id": transaction.id, "description": "First" },
            { "id": transaction.id, "description": "Second" },
        ] }))
        .await
        .assert_forbidden();
    app.patch("/api/transactions/bulk")
        .acting_as(&user)
        .json(json!({ "transactions": [{ "id": "42", "description": null }] }))
        .await
        .assert_unprocessable()
        .assert_invalid(&["transactions.0.id", "transactions.0.description"]);

    assert_eq!(reloaded(&transaction).await?.description, "Old description");

    Ok(())
}

#[laravel::test]
async fn an_unknown_category_source_selects_nothing_and_null_ids_are_refused(app: Application) -> laravel::Result<()> {
    let user = User::factory().onboarded().create().await?;
    let account = create!(Account::factory() { user_id: user.id }).await?;
    let transaction = row(&user, &account).await?;

    app.patch("/transactions/bulk")
        .acting_as(&user)
        .json(json!({ "filters": { "category_source": "ai_v2" }, "notes": "Changed" }))
        .await
        .assert_ok()
        .assert_json(json!({ "count": 0 }));
    app.patch("/transactions/bulk")
        .acting_as(&user)
        .json(json!({ "transaction_ids": null, "notes": "Changed" }))
        .await
        .assert_unprocessable()
        .assert_invalid(&["transaction_ids"]);

    assert_eq!(reloaded(&transaction).await?.notes.as_deref(), Some("Old notes"));

    Ok(())
}
