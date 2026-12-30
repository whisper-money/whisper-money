//! Changing many transactions at once, from the transactions page and from the session API.

use app::enums::CategorySource;
use app::events::TransactionUpdated;
use app::jobs::ReassignTransactionsToBudgets;
use app::models::{Account, AutomationRule, Category, Label, Transaction, User};
use laravel::model::create;
use laravel::numeric::Decimal;
use laravel::str::{Uuid, uuid};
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

/// Labels are read back in no set order.
fn sorted(ids: impl Into<Vec<Uuid>>) -> Vec<Uuid> {
    let mut ids = ids.into();
    ids.sort();
    ids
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
async fn the_uncategorized_filter_changes_only_the_rows_it_matches(app: Application) -> laravel::Result<()> {
    let user = User::factory().onboarded().create().await?;
    let account = create!(Account::factory() { user_id: user.id }).await?;
    let other_account = create!(Account::factory() { user_id: user.id }).await?;
    let (food, travel) = (
        create!(Category::factory() { user_id: user.id }).await?,
        create!(Category::factory() { user_id: user.id }).await?,
    );
    let label = create!(Label::factory() { user_id: user.id }).await?;
    let mut rows = Vec::new();
    for (account_id, category_id, day) in [
        (account.id, None, date(2026, 1, 15)),
        (other_account.id, None, date(2026, 1, 15)),
        (account.id, None, date(2026, 3, 15)),
        (account.id, Some(food.id), date(2026, 1, 15)),
        (account.id, Some(travel.id), date(2026, 1, 15)),
    ] {
        rows.push(
            create!(Transaction::factory() {
                user_id: user.id,
                account_id,
                category_id,
                transaction_date: day,
                notes: None,
            })
            .await?,
        );
    }
    rows[4].sync_labels([label.id]).await?;

    for (name, filters, matched) in [
        ("alone", json!({ "category_ids": ["uncategorized"] }), vec![0, 1, 2]),
        (
            "with a category",
            json!({ "category_ids": ["uncategorized", food.id] }),
            vec![0, 1, 2, 3],
        ),
        (
            "with a label",
            json!({ "category_ids": ["uncategorized"], "label_ids": [label.id] }),
            vec![0, 1, 2, 4],
        ),
        (
            "with dates",
            json!({ "category_ids": ["uncategorized"], "date_from": "2026-01-01", "date_to": "2026-01-31" }),
            vec![0, 1],
        ),
        (
            "with an account",
            json!({ "category_ids": ["uncategorized"], "account_ids": [account.id] }),
            vec![0, 2],
        ),
    ] {
        app.patch("/transactions/bulk")
            .acting_as(&user)
            .json(json!({ "filters": filters, "notes": name }))
            .await
            .assert_ok()
            .assert_json(json!({ "count": matched.len() }));

        let mut changed = Vec::new();
        for (index, row) in rows.iter().enumerate() {
            if reloaded(row).await?.notes.as_deref() == Some(name) {
                changed.push(index);
            }
        }
        assert_eq!(changed, matched, "{name}");
    }

    // The edit that takes the rows out of the filter that selected them.
    app.patch("/transactions/bulk")
        .acting_as(&user)
        .json(json!({
            "filters": { "category_ids": ["uncategorized"], "date_to": "2026-01-31" },
            "category_id": food.id,
            "label_ids": [label.id],
            "ownership_percentage": 50,
        }))
        .await
        .assert_ok()
        .assert_json(json!({ "count": 2 }));

    for edited in &rows[..2] {
        let edited = reloaded(edited).await?;
        assert_eq!(edited.category_id, Some(food.id));
        assert_eq!(edited.ownership_percentage, Some("50".parse::<Decimal>()?));
        assert_eq!(edited.label_ids().await?, [label.id]);
    }
    for (untouched, category_id) in [(&rows[2], None), (&rows[3], Some(food.id)), (&rows[4], Some(travel.id))] {
        let untouched = reloaded(untouched).await?;
        assert_eq!(untouched.category_id, category_id);
        assert_eq!(untouched.ownership_percentage, None);
    }
    assert!(rows[2].label_ids().await?.is_empty());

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
async fn added_labels_join_the_ones_each_row_carries(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let user = User::factory().onboarded().create().await?;
    let account = create!(Account::factory() { user_id: user.id }).await?;
    let (own, added, second) = (
        create!(Label::factory() { user_id: user.id }).await?,
        create!(Label::factory() { user_id: user.id }).await?,
        create!(Label::factory() { user_id: user.id }).await?,
    );
    let archived = create!(Label::factory().archived() { user_id: user.id }).await?;
    let mut rows = Vec::new();
    for carried in [vec![own.id], vec![archived.id], vec![added.id], vec![]] {
        let row = row(&user, &account).await?;
        row.sync_labels(carried).await?;
        rows.push(row);
    }
    let ids: Vec<_> = rows.iter().map(|row| row.id).collect();

    app.patch("/transactions/bulk")
        .acting_as(&user)
        .json(json!({ "transaction_ids": ids, "add_label_ids": [added.id, added.id] }))
        .await
        .assert_ok()
        .assert_json(json!({ "count": 4 }));
    assert_eq!(sorted(rows[0].label_ids().await?), sorted([own.id, added.id]));
    assert_eq!(sorted(rows[1].label_ids().await?), sorted([archived.id, added.id]));
    assert_eq!(sorted(rows[2].label_ids().await?), sorted([added.id]));
    assert_eq!(sorted(rows[3].label_ids().await?), sorted([added.id]));
    queue.assert_pushed_where::<ReassignTransactionsToBudgets>(|job| job.transaction_ids.len() == 4);

    app.patch("/transactions/bulk")
        .acting_as(&user)
        .json(json!({ "filters": {}, "add_label_ids": [second.id] }))
        .await
        .assert_ok();
    assert_eq!(
        sorted(rows[0].label_ids().await?),
        sorted([own.id, added.id, second.id])
    );
    assert_eq!(
        sorted(rows[1].label_ids().await?),
        sorted([archived.id, added.id, second.id])
    );

    Ok(())
}

#[laravel::test]
async fn added_labels_are_checked_and_never_sent_with_a_replacement(app: Application) -> laravel::Result<()> {
    let user = User::factory().onboarded().create().await?;
    let stranger = User::factory().onboarded().create().await?;
    let account = create!(Account::factory() { user_id: user.id }).await?;
    let own = create!(Label::factory() { user_id: user.id }).await?;
    let foreign = create!(Label::factory() { user_id: stranger.id }).await?;
    let archived = create!(Label::factory().archived() { user_id: user.id }).await?;
    let row = row(&user, &account).await?;
    row.sync_labels([own.id]).await?;

    app.patch("/transactions/bulk")
        .acting_as(&user)
        .json(json!({ "transaction_ids": [row.id], "add_label_ids": [foreign.id, archived.id, "nope"] }))
        .await
        .assert_unprocessable()
        .assert_invalid(&["add_label_ids.0", "add_label_ids.1", "add_label_ids.2"]);
    app.patch("/transactions/bulk")
        .acting_as(&user)
        .json(json!({ "transaction_ids": [row.id], "label_ids": [], "add_label_ids": [own.id] }))
        .await
        .assert_unprocessable()
        .assert_invalid(&["add_label_ids"]);
    assert_eq!(row.label_ids().await?, [own.id]);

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
    let foreign_category = create!(Category::factory() { user_id: stranger.id }).await?;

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
            "filters": {
                "cashflow_block": "fixed",
                "category_ids": ["uncategorized", "none", foreign_category.id, uuid()],
            },
            "category_id": theirs.id,
        }))
        .await
        .assert_unprocessable()
        .assert_invalid(&[
            "transaction_ids",
            "filters.date_from",
            "filters.date_to",
            "filters.category_ids.1",
            "filters.category_ids.2",
            "filters.category_ids.3",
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
async fn the_api_keeps_its_known_bugs(app: Application) -> laravel::Result<()> {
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
