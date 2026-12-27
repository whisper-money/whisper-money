//! `tests/Feature/TransactionSourceDescriptionTest.php` and
//! `TransactionSourceDescriptionConsumersTest.php`: renaming a transaction keeps the description it
//! arrived with, which import dedup and recurring charges go on reading.

use app::models::{Account, Transaction, User};
use app::services::forecast::suggestions;
use app::services::transaction_splitter::{self, Part};
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::time::civil::date;
use serde_json::json;

async fn fresh(transaction: &Transaction) -> laravel::Result<Transaction> {
    Ok(Transaction::find(transaction.id).await?.expect("the transaction"))
}

/// As a row the migration's backfill hasn't reached.
async fn without_source(transaction: &Transaction) -> laravel::Result<Transaction> {
    Transaction::query()
        .filter(Transaction::id.eq(transaction.id))
        .update()
        .source_description(None::<String>)
        .await?;

    fresh(transaction).await
}

#[laravel::test]
async fn a_row_records_the_description_it_arrived_with_unless_the_insert_set_its_own(
    _app: Application,
) -> laravel::Result<()> {
    let arrived = create!(Transaction::factory().imported() { description: "AMAZON EU" }).await?;
    let explicit = create!(Transaction::factory().imported() {
        description: "Amazon",
        source_description: Some("AMZN MKTP".to_owned()),
    })
    .await?;

    assert_eq!(fresh(&arrived).await?.source_description.as_deref(), Some("AMAZON EU"));
    assert_eq!(fresh(&explicit).await?.source_description.as_deref(), Some("AMZN MKTP"));

    Ok(())
}

#[laravel::test]
async fn renaming_a_bank_row_leaves_its_source_description_alone(_app: Application) -> laravel::Result<()> {
    let mut transaction = create!(Transaction::factory().enable_banking() { description: "BIZUM ENVIADO 123" }).await?;

    update!(transaction {
        description: "Dinner with Ana"
    })
    .await?;

    let renamed = fresh(&transaction).await?;
    assert_eq!(renamed.description, "Dinner with Ana");
    assert_eq!(renamed.source_text(), "BIZUM ENVIADO 123");
    assert!(renamed.is_description_edited());

    Ok(())
}

#[laravel::test]
async fn a_row_the_backfill_has_not_reached_falls_back_to_its_description(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let account = create!(Account::factory() { user_id: user.id }).await?;
    let transaction = create!(Transaction::factory().imported() {
        user_id: user.id,
        account_id: account.id,
        transaction_date: date(2026, 1, 15),
        amount: -2_500_i64,
        description: "ENDESA RECIBO",
    })
    .await?;

    let transaction = without_source(&transaction).await?;

    assert_eq!(transaction.source_text(), "ENDESA RECIBO");
    assert!(!transaction.is_description_edited());
    app.post("/api/transactions/check-duplicates")
        .acting_as(&user)
        .json(json!({
            "account_id": account.id,
            "transactions": [{ "transaction_date": "2026-01-15", "amount": -2500, "description": "ENDESA RECIBO" }],
        }))
        .await
        .assert_ok()
        .assert_json_path("duplicates", json!([true]));

    Ok(())
}

#[laravel::test]
async fn every_split_part_gets_the_original_source_description(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let account = create!(Account::factory() { user_id: user.id }).await?;
    let original = create!(Transaction::factory().imported() {
        user_id: user.id,
        account_id: account.id,
        category_id: None,
        description: "Weekly shop",
        source_description: Some("MERCADONA VALENCIA".to_owned()),
        amount: -10_000_i64,
    })
    .await?;
    let part = |amount: i64| Part {
        amount,
        category_id: None,
        label_ids: Vec::new(),
    };

    let parts = transaction_splitter::split(&original, &[part(-6_000), part(-4_000)]).await?;

    assert_eq!(parts.len(), 2);
    for part in &parts {
        assert_eq!(
            fresh(part).await?.source_description.as_deref(),
            Some("MERCADONA VALENCIA")
        );
    }

    Ok(())
}

#[laravel::test]
async fn a_renamed_charge_stays_in_its_recurring_group(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let account = create!(Account::factory() { user_id: user.id }).await?;
    let mut charges = Vec::new();
    for month in 9..=11 {
        charges.push(
            create!(Transaction::factory().imported() {
                user_id: user.id,
                account_id: account.id,
                transaction_date: date(2026, month, 1),
                amount: -1_599_i64,
                description: format!("NETFLIX.COM 2026-{month:02}-01"),
            })
            .await?,
        );
    }
    update!(charges[1] {
        description: "Movies subscription"
    })
    .await?;

    let groups = suggestions::groups(&charges);

    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].0, "netflix com");
    assert_eq!(groups[0].1.len(), 3);

    Ok(())
}
