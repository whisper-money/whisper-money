//! `TransactionSplitController` with `TransactionSplitter`, and `TransactionExportController` with
//! `TransactionCsvExporter`, ported from `SplitTransactionTest.php` and `TransactionExportTest.php`.

use app::enums::{CategorySource, TransactionSource};
use app::events::{TransactionCreated, TransactionDeleted, TransactionUpdated};
use app::models::concerns::SoftDeletes;
use app::models::{Account, Bank, Category, Label, Transaction, User};
use laravel::event;
use laravel::model::create;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::date;
use serde_json::json;

async fn original(user: &User, amount: i64) -> laravel::Result<Transaction> {
    let account = create!(Account::factory() { user_id: user.id }).await?;
    create!(Transaction::factory().enable_banking() {
        user_id: user.id,
        account_id: account.id,
        amount,
        category_id: None::<laravel::str::Uuid>,
        dedup_fingerprint: Some("fingerprint".to_owned()),
        external_transaction_id: Some("bank-ref".to_owned()),
    })
    .await
}

async fn parts_of(original: &Transaction) -> laravel::Result<Vec<Transaction>> {
    Transaction::query()
        .filter(Transaction::split_parent_id.eq(original.id) & Transaction::not_deleted())
        .order_by(Transaction::amount)
        .get()
        .await
}

#[laravel::test]
async fn a_split_replaces_the_original_with_its_parts(app: Application) -> laravel::Result<()> {
    let user = User::factory().onboarded().create().await?;
    let category = create!(Category::factory() { user_id: user.id }).await?;
    let label = create!(Label::factory() { user_id: user.id }).await?;
    let original = original(&user, -5_340).await?;
    let events = event::fake();

    let response = app
        .post(format!("/transactions/{}/split", original.id))
        .acting_as(&user)
        .json(json!({ "splits": [
            { "amount": -3_490, "category_id": category.id, "label_ids": [label.id] },
            { "amount": -1_850 },
        ] }))
        .await;
    response.assert_created();
    let data = response.json()["data"].clone();
    assert_eq!(data.as_array().map(Vec::len), Some(2));
    assert!(data[0].get("ai_confidence").is_none() && data[0].get("labels").is_some());

    let parts = parts_of(&original).await?;
    assert_eq!(parts.iter().map(|part| part.amount).sum::<i64>(), -5_340);
    let (first, last) = (&parts[0], &parts[1]);
    assert_eq!(
        (first.category_id, first.category_source),
        (Some(category.id), Some(CategorySource::Manual))
    );
    assert_eq!(first.label_ids().await?, [label.id]);
    assert_eq!((last.category_id, last.category_source), (None, None));
    for part in &parts {
        assert_eq!(part.source, TransactionSource::EnableBanking);
        assert_eq!(part.description, original.description);
        assert_eq!(
            (
                part.external_transaction_id.as_deref(),
                part.dedup_fingerprint.as_deref()
            ),
            (None, None)
        );
    }
    let trashed = Transaction::query()
        .filter(Transaction::id.eq(original.id))
        .first()
        .await?
        .expect("kept");
    assert!(trashed.is_deleted());
    assert_eq!(trashed.dedup_fingerprint.as_deref(), Some("fingerprint"));
    events.assert_dispatched_times::<TransactionCreated>(2);
    events.assert_dispatched_where::<TransactionDeleted>(|event| event.transaction.id == original.id);

    Ok(())
}

#[laravel::test]
async fn parts_must_divide_the_original(app: Application) -> laravel::Result<()> {
    let user = User::factory().onboarded().create().await?;
    let stranger = User::factory().onboarded().create().await?;
    let original = original(&user, -5_340).await?;

    for splits in [
        json!([{ "amount": -3_000 }, { "amount": -1_000 }]),
        json!([{ "amount": -6_340 }, { "amount": 1_000 }]),
        json!([{ "amount": -5_340 }, { "amount": 0 }]),
        json!([{ "amount": -5_340 }]),
    ] {
        app.post(format!("/transactions/{}/split", original.id))
            .acting_as(&user)
            .json(json!({ "splits": splits }))
            .await
            .assert_unprocessable()
            .assert_invalid(&["splits"]);
    }
    app.post(format!("/transactions/{}/split", original.id))
        .acting_as(&stranger)
        .json(json!({ "splits": [{ "amount": -3_490 }, { "amount": -1_850 }] }))
        .await
        .assert_forbidden();
    assert!(parts_of(&original).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn merging_brings_the_original_back_and_drops_the_parts(app: Application) -> laravel::Result<()> {
    let user = User::factory().onboarded().create().await?;
    let original = original(&user, -5_340).await?;
    app.post(format!("/transactions/{}/split", original.id))
        .acting_as(&user)
        .json(json!({ "splits": [{ "amount": -3_490 }, { "amount": -1_850 }] }))
        .await
        .assert_created();
    let part = parts_of(&original).await?.remove(0);

    app.post(format!("/transactions/{}/split", part.id))
        .acting_as(&user)
        .json(json!({ "splits": [{ "amount": -1_745 }, { "amount": -1_745 }] }))
        .await
        .assert_unprocessable()
        .assert_invalid(&["transaction_id"]);

    let events = event::fake();
    app.delete(format!("/transactions/{}/split", part.id))
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_json_path("data.id", json!(original.id))
        .assert_json_path("data.amount", json!(-5_340));

    assert!(parts_of(&original).await?.is_empty());
    let restored = Transaction::query()
        .filter(Transaction::id.eq(original.id))
        .first()
        .await?
        .expect("kept");
    assert!(!restored.is_deleted());
    events.assert_dispatched_times::<TransactionDeleted>(2);
    events.assert_dispatched_where::<TransactionUpdated>(|event| event.transaction.id == original.id);

    app.delete(format!("/transactions/{}/split", original.id))
        .acting_as(&user)
        .json(json!({}))
        .await
        .assert_unprocessable()
        .assert_invalid(&["transaction_id"]);

    Ok(())
}

#[laravel::test]
async fn the_export_writes_the_expected_csv_bytes(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-03-20T10:00:00Z".parse::<Timestamp>()?);
    let user = User::factory().onboarded().create().await?;
    let bank = create!(Bank::factory() { name: "Acme Bank" }).await?;
    let account = create!(Account::factory() { user_id: user.id, name: "Checking", bank_id: Some(bank.id) }).await?;
    let category = create!(Category::factory() { user_id: user.id, name: "Groceries" }).await?;
    let shop = create!(Transaction::factory() {
        user_id: user.id,
        account_id: account.id,
        category_id: Some(category.id),
        description: "Corner shop, \"the good one\"",
        transaction_date: date(2026, 3, 14),
        amount: -1_250,
        currency_code: "EUR",
        notes: Some("+1 for this".to_owned()),
        creditor_name: Some("Corner Shop SL".to_owned()),
        debtor_name: None::<String>,
    })
    .await?;
    let home = create!(Label::factory() { user_id: user.id, name: "Home" }).await?;
    shop.sync_labels([home.id]).await?;
    create!(Transaction::factory() {
        user_id: user.id,
        account_id: account.id,
        category_id: None::<laravel::str::Uuid>,
        description: "Ramen",
        transaction_date: date(2026, 3, 15),
        amount: 1_500,
        currency_code: "JPY",
        notes: None::<String>,
        creditor_name: None::<String>,
        debtor_name: None::<String>,
    })
    .await?;

    let response = app.post("/transactions/export").acting_as(&user).await;
    response
        .assert_ok()
        .assert_header("content-type", "text/csv; charset=UTF-8")
        .assert_header(
            "content-disposition",
            "attachment; filename=transactions-2026-03-20.csv",
        )
        .assert_header("x-accel-buffering", "no");
    assert_eq!(
        response.text(),
        "\u{FEFF}Date,Description,Amount,Currency,Account,Bank,Category,Labels,Notes,Creditor,Debtor\n\
         2026-03-15,Ramen,1500,JPY,Checking,\"Acme Bank\",,,,,\n\
         2026-03-14,\"Corner shop, \"\"the good one\"\"\",-12.50,EUR,Checking,\"Acme Bank\",Groceries,Home,\"'+1 for this\",\"Corner Shop SL\",\n"
    );

    app.post("/transactions/export")
        .acting_as(&user)
        .json(json!({ "ids": [shop.id], "search": "Ramen" }))
        .await
        .assert_ok();
    app.post("/transactions/export")
        .acting_as(&user)
        .json(json!({ "ids": ["not-a-uuid"] }))
        .await
        .assert_unprocessable()
        .assert_invalid(&["ids.0"]);

    Ok(())
}
