//! `TransactionController@store/update/destroy` and `ManualBalanceAdjuster`, ported from the write
//! cases of `tests/Feature/TransactionTest.php` and `IdorVulnerabilityTest.php`.

use app::actions::transactions::{self, TransactionChanges};
use app::enums::{AccountType, CategorySource, TransactionSource};
use app::events::{TransactionCreated, TransactionDeleted, TransactionUpdated};
use app::models::concerns::SoftDeletes;
use app::models::{Account, AccountBalance, AutomationRule, Category, ExchangeRate, Label, Transaction, User};
use laravel::event;
use laravel::model::create;
use laravel::numeric::Decimal;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::civil::{Date, date};
use laravel::validation::Sometimes;
use serde_json::{Value, json};

async fn manual_account(user: &User, currency_code: &str) -> laravel::Result<Account> {
    create!(Account::factory().of_type(AccountType::Checking) { user_id: user.id, currency_code }).await
}

async fn balance_on(account: &Account, day: Date, balance: i64) -> laravel::Result<AccountBalance> {
    create!(AccountBalance {
        account_id: account.id,
        balance_date: day,
        balance
    })
    .await
}

async fn balances_of(account: &Account) -> laravel::Result<Vec<(Date, i64)>> {
    Ok(account
        .balances()
        .order_by(AccountBalance::balance_date)
        .get()
        .await?
        .into_iter()
        .map(|balance| (balance.balance_date, balance.balance))
        .collect())
}

async fn manual_transaction(
    account: &Account,
    day: Date,
    amount: i64,
    currency_code: &str,
) -> laravel::Result<Transaction> {
    create!(Transaction::factory() {
        user_id: account.user_id,
        account_id: account.id,
        transaction_date: day,
        amount,
        currency_code,
        source: TransactionSource::ManuallyCreated,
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

fn new_row(account: &Account, day: &str, amount: i64, currency_code: &str) -> Value {
    json!({
        "account_id": account.id,
        "description": "Card payment",
        "transaction_date": day,
        "amount": amount,
        "currency_code": currency_code,
        "source": "manually_created",
        "update_balance": true,
    })
}

#[laravel::test]
async fn a_created_transaction_answers_with_the_fields_it_filled(app: Application) -> laravel::Result<()> {
    let user = User::factory().onboarded().create().await?;
    let account = manual_account(&user, "EUR").await?;
    let category = create!(Category::factory() { user_id: user.id }).await?;
    let label = create!(Label::factory() { user_id: user.id }).await?;
    let events = event::fake();

    let response = app
        .post("/transactions")
        .acting_as(&user)
        .json(json!({
            "account_id": account.id,
            "category_id": category.id,
            "description": "Savings plan",
            "transaction_date": "2026-03-02",
            "amount": "-5000",
            "currency_code": "EUR",
            "source": "imported",
            "external_transaction_id": "tr-3f1c9a",
            "label_ids": [label.id],
        }))
        .await;
    response.assert_created();

    let data = response.json()["data"].clone();
    let mut keys: Vec<&str> = data.as_object().unwrap().keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        [
            "account_id",
            "amount",
            "category_id",
            "created_at",
            "currency_code",
            "description",
            "id",
            "labels",
            "source",
            "source_description",
            "transaction_date",
            "updated_at",
            "user_id",
        ]
    );
    assert_eq!(data["amount"], -5000);
    assert_eq!(data["labels"][0]["id"], json!(label.id));

    let stored = Transaction::query()
        .filter(Transaction::user_id.eq(user.id))
        .first()
        .await?
        .unwrap();
    assert_eq!(stored.external_transaction_id.as_deref(), Some("tr-3f1c9a"));
    assert_eq!(stored.category_source, None);
    assert_eq!(stored.space_id, account.space_id);
    events.assert_dispatched_where::<TransactionCreated>(|event| event.transaction.id == stored.id);

    Ok(())
}

#[laravel::test]
async fn a_client_may_name_the_id_of_the_row_it_creates(app: Application) -> laravel::Result<()> {
    let user = User::factory().onboarded().create().await?;
    let account = manual_account(&user, "EUR").await?;
    let id = laravel::str::uuid7();
    let mut row = new_row(&account, "2026-03-02", -250, "EUR");
    row["id"] = json!(id);

    app.post("/transactions")
        .acting_as(&user)
        .json(row)
        .await
        .assert_created()
        .assert_json_path("data.id", id.to_string());

    Ok(())
}

#[laravel::test]
async fn creating_shifts_the_day_and_every_later_balance(app: Application) -> laravel::Result<()> {
    let user = User::factory().onboarded().create().await?;
    let account = manual_account(&user, "USD").await?;
    balance_on(&account, date(2025, 11, 10), 50_000).await?;
    balance_on(&account, date(2025, 11, 12), 52_500).await?;

    app.post("/transactions")
        .acting_as(&user)
        .json(new_row(&account, "2025-11-11", -2_500, "USD"))
        .await
        .assert_created();

    assert_eq!(
        balances_of(&account).await?,
        [
            (date(2025, 11, 10), 50_000),
            (date(2025, 11, 11), 47_500),
            (date(2025, 11, 12), 50_000)
        ]
    );

    Ok(())
}

#[laravel::test]
async fn the_first_transaction_seeds_a_balance_equal_to_its_amount(app: Application) -> laravel::Result<()> {
    let user = User::factory().onboarded().create().await?;
    let account = manual_account(&user, "USD").await?;

    app.post("/transactions")
        .acting_as(&user)
        .json(new_row(&account, "2025-11-11", 2_500, "USD"))
        .await
        .assert_created();

    assert_eq!(balances_of(&account).await?, [(date(2025, 11, 11), 2_500)]);

    Ok(())
}

#[laravel::test]
async fn balances_move_only_when_asked_and_never_on_a_connected_account_or_a_card(
    app: Application,
) -> laravel::Result<()> {
    let user = User::factory().onboarded().create().await?;
    let manual = manual_account(&user, "EUR").await?;
    let connected = create!(Account::factory().connected() { user_id: user.id, currency_code: "EUR" }).await?;
    let card =
        create!(Account::factory().of_type(AccountType::CreditCard) { user_id: user.id, currency_code: "EUR" }).await?;
    for account in [&manual, &connected, &card] {
        balance_on(account, date(2025, 11, 11), 100_000).await?;
    }

    let mut unasked = new_row(&manual, "2025-11-11", -2_500, "EUR");
    unasked["update_balance"] = json!(false);
    app.post("/transactions")
        .acting_as(&user)
        .json(unasked)
        .await
        .assert_created();
    for account in [&connected, &card] {
        app.post("/transactions")
            .acting_as(&user)
            .json(new_row(account, "2025-11-11", -2_500, "EUR"))
            .await
            .assert_created();
    }

    for account in [&manual, &connected, &card] {
        assert_eq!(balances_of(account).await?, [(date(2025, 11, 11), 100_000)]);
    }

    Ok(())
}

#[laravel::test]
async fn a_foreign_currency_row_moves_the_balance_by_its_converted_amount(app: Application) -> laravel::Result<()> {
    let user = User::factory().onboarded().create().await?;
    let account = manual_account(&user, "EUR").await?;
    create!(ExchangeRate::factory() {
        base_currency: "eur",
        date: date(2025, 11, 11),
        rates: json!({ "eur": 1.0, "usd": 2.0 }),
    })
    .await?;
    balance_on(&account, date(2025, 11, 11), 100_000).await?;

    app.post("/transactions")
        .acting_as(&user)
        .json(new_row(&account, "2025-11-11", -12_000, "USD"))
        .await
        .assert_created();
    assert_eq!(balances_of(&account).await?, [(date(2025, 11, 11), 94_000)]);

    let transaction = Transaction::query()
        .filter(Transaction::account_id.eq(account.id))
        .first()
        .await?
        .unwrap();
    app.delete(format!("/transactions/{}", transaction.id))
        .acting_as(&user)
        .json(json!({ "update_balance": true }))
        .await
        .assert_ok()
        .assert_json(json!({ "message": "Transaction deleted successfully" }));
    assert_eq!(balances_of(&account).await?, [(date(2025, 11, 11), 100_000)]);

    Ok(())
}

#[laravel::test]
async fn a_currency_without_a_rate_leaves_the_balance_alone(app: Application) -> laravel::Result<()> {
    let user = User::factory().onboarded().create().await?;
    let account = manual_account(&user, "EUR").await?;
    create!(ExchangeRate::factory() {
        base_currency: "eur",
        date: date(2025, 11, 11),
        rates: json!({ "eur": 1.0 }),
    })
    .await?;
    balance_on(&account, date(2025, 11, 11), 100_000).await?;

    app.post("/transactions")
        .acting_as(&user)
        .json(new_row(&account, "2025-11-11", -12_000, "USD"))
        .await
        .assert_created();

    assert_eq!(balances_of(&account).await?, [(date(2025, 11, 11), 100_000)]);

    Ok(())
}

#[laravel::test]
async fn editing_moves_the_balance_off_the_old_values_and_onto_the_new_ones(app: Application) -> laravel::Result<()> {
    let user = User::factory().onboarded().create().await?;
    let from = manual_account(&user, "EUR").await?;
    let to = manual_account(&user, "EUR").await?;
    balance_on(&from, date(2025, 11, 10), 10_000).await?;
    balance_on(&from, date(2025, 11, 20), 7_500).await?;
    balance_on(&to, date(2025, 11, 1), 1_000).await?;
    let transaction = manual_transaction(&from, date(2025, 11, 10), -2_500, "EUR").await?;
    let events = event::fake();

    app.patch(format!("/transactions/{}", transaction.id))
        .acting_as(&user)
        .json(json!({
            "account_id": to.id,
            "transaction_date": "2025-11-15",
            "amount": 4_000,
            "update_balance": true,
        }))
        .await
        .assert_ok()
        .assert_json_path("data.amount", 4_000)
        .assert_json_path("learned_rule", Value::Null);

    assert_eq!(
        balances_of(&from).await?,
        [(date(2025, 11, 10), 12_500), (date(2025, 11, 20), 10_000)]
    );
    assert_eq!(
        balances_of(&to).await?,
        [(date(2025, 11, 1), 1_000), (date(2025, 11, 15), 5_000)]
    );
    events.assert_dispatched_where::<TransactionUpdated>(|event| {
        event.was_changed(&["amount"]) && event.was_changed(&["account_id"]) && !event.was_changed(&["notes"])
    });

    Ok(())
}

#[laravel::test]
async fn editing_only_the_currency_reconverts_the_balance(app: Application) -> laravel::Result<()> {
    let user = User::factory().onboarded().create().await?;
    let account = manual_account(&user, "EUR").await?;
    create!(ExchangeRate::factory() {
        base_currency: "eur",
        date: date(2025, 11, 11),
        rates: json!({ "eur": 1.0, "usd": 2.0 }),
    })
    .await?;
    balance_on(&account, date(2025, 11, 11), 102_500).await?;
    let transaction = manual_transaction(&account, date(2025, 11, 11), 2_500, "EUR").await?;

    app.patch(format!("/transactions/{}", transaction.id))
        .acting_as(&user)
        .json(json!({ "currency_code": "USD", "update_balance": true }))
        .await
        .assert_ok();

    assert_eq!(balances_of(&account).await?, [(date(2025, 11, 11), 101_250)]);

    Ok(())
}

#[laravel::test]
async fn an_edit_that_touches_no_balance_column_leaves_the_balance_alone(app: Application) -> laravel::Result<()> {
    let user = User::factory().onboarded().create().await?;
    let account = manual_account(&user, "EUR").await?;
    balance_on(&account, date(2025, 11, 11), 100_000).await?;
    let transaction = manual_transaction(&account, date(2025, 11, 11), -2_500, "EUR").await?;

    app.patch(format!("/transactions/{}", transaction.id))
        .acting_as(&user)
        .json(json!({ "notes": "Trip", "amount": -2_500, "update_balance": true }))
        .await
        .assert_ok();
    app.patch(format!("/transactions/{}", transaction.id))
        .acting_as(&user)
        .json(json!({ "amount": -9_000 }))
        .await
        .assert_ok();

    assert_eq!(balances_of(&account).await?, [(date(2025, 11, 11), 100_000)]);
    assert_eq!(reloaded(&transaction).await?.amount, -9_000);

    Ok(())
}

#[laravel::test]
async fn an_imported_row_keeps_its_amount_and_account_but_moves_its_date(app: Application) -> laravel::Result<()> {
    let user = User::factory().onboarded().create().await?;
    let account = manual_account(&user, "EUR").await?;
    let other = manual_account(&user, "EUR").await?;
    let transaction = create!(Transaction::factory().enable_banking() {
        user_id: user.id,
        account_id: account.id,
        amount: 2_500,
        transaction_date: date(2026, 8, 27),
    })
    .await?;

    for day in ["2026-09-01", "2026-10-05"] {
        app.patch(format!("/transactions/{}", transaction.id))
            .acting_as(&user)
            .json(json!({ "amount": 9_900, "account_id": other.id, "transaction_date": day }))
            .await
            .assert_ok();
    }

    let edited = reloaded(&transaction).await?;
    assert_eq!(
        (
            edited.amount,
            edited.account_id,
            edited.transaction_date,
            edited.source_date
        ),
        (2_500, account.id, date(2026, 10, 5), Some(date(2026, 8, 27)))
    );

    Ok(())
}

#[laravel::test]
async fn a_part_of_a_split_keeps_its_date_and_cannot_be_deleted(app: Application) -> laravel::Result<()> {
    let user = User::factory().onboarded().create().await?;
    let account = manual_account(&user, "EUR").await?;
    let original = manual_transaction(&account, date(2026, 8, 27), -5_000, "EUR").await?;
    let part = create!(Transaction::factory() {
        user_id: user.id,
        account_id: account.id,
        split_parent_id: original.id,
        transaction_date: date(2026, 8, 27),
        source: TransactionSource::ManuallyCreated,
    })
    .await?;

    app.patch(format!("/transactions/{}", part.id))
        .acting_as(&user)
        .json(json!({ "transaction_date": "2026-09-01" }))
        .await
        .assert_ok();
    app.delete(format!("/transactions/{}", part.id))
        .acting_as(&user)
        .await
        .assert_unprocessable()
        .assert_json(json!({
            "message": "This transaction is part of a split. Merge the split back before deleting it.",
        }));

    let kept = reloaded(&part).await?;
    assert_eq!((kept.transaction_date, kept.is_deleted()), (date(2026, 8, 27), false));

    Ok(())
}

#[laravel::test]
async fn a_new_category_is_a_manual_assignment(app: Application) -> laravel::Result<()> {
    let user = User::factory().onboarded().create().await?;
    let account = manual_account(&user, "EUR").await?;
    let category = create!(Category::factory() { user_id: user.id }).await?;
    let mut transaction = manual_transaction(&account, date(2026, 1, 1), -100, "EUR").await?;
    transaction
        .update()
        .category_id(None::<laravel::str::Uuid>)
        .category_source(Some(CategorySource::Ai))
        .await?;

    app.patch(format!("/transactions/{}", transaction.id))
        .acting_as(&user)
        .json(json!({ "category_id": category.id }))
        .await
        .assert_ok();

    let edited = reloaded(&transaction).await?;
    assert_eq!(
        (edited.category_id, edited.category_source),
        (Some(category.id), Some(CategorySource::Manual))
    );

    app.patch(format!("/transactions/{}", transaction.id))
        .acting_as(&user)
        .json(json!({ "category_id": null }))
        .await
        .assert_ok();
    let cleared = reloaded(&transaction).await?;
    assert_eq!((cleared.category_id, cleared.category_source), (None, None));

    Ok(())
}

/// The API's and the MCP's writers, which dispatch the event with the columns they wrote.
#[laravel::test]
async fn the_shared_writers_make_a_category_manual_and_report_what_changed(_app: Application) -> laravel::Result<()> {
    let user = User::factory().onboarded().create().await?;
    let account = manual_account(&user, "EUR").await?;
    let category = create!(Category::factory() { user_id: user.id }).await?;
    let rule = create!(AutomationRule::factory() { user_id: user.id }).await?;
    let mut guessed = manual_transaction(&account, date(2026, 1, 1), -100, "EUR").await?;
    guessed
        .update()
        .category_id(None::<Uuid>)
        .category_source(Some(CategorySource::Rule))
        .ai_confidence(Some("0.9".parse::<Decimal>()?))
        .categorized_by_rule_id(Some(rule.id))
        .await?;
    let columns = [
        "category_id",
        "category_source",
        "ai_confidence",
        "categorized_by_rule_id",
    ];
    let events = event::fake();

    let changes = TransactionChanges {
        category_id: Sometimes::Present(Some(category.id)),
        ..TransactionChanges::default()
    };
    let (updated, _) = transactions::update(guessed.clone(), changes, false).await?;
    assert_manual(&updated, &category).await?;
    events.assert_dispatched_where::<TransactionUpdated>(|event| {
        columns
            .iter()
            .all(|column| event.changed.iter().any(|changed| changed == column))
    });

    guessed = updated;
    guessed
        .update()
        .category_source(Some(CategorySource::Rule))
        .ai_confidence(Some("0.9".parse::<Decimal>()?))
        .categorized_by_rule_id(Some(rule.id))
        .await?;
    let events = event::fake();

    let categorized = transactions::categorize(guessed, Some(category.id)).await?;
    assert_manual(&categorized, &category).await?;
    events.assert_dispatched_where::<TransactionUpdated>(|event| {
        event.changed
            == [
                "category_source",
                "ai_confidence",
                "categorized_by_rule_id",
                "updated_at",
            ]
    });

    // The same choice again writes nothing and dispatches nothing.
    let events = event::fake();
    transactions::categorize(categorized, Some(category.id)).await?;
    events.assert_not_dispatched::<TransactionUpdated>();

    Ok(())
}

async fn assert_manual(transaction: &Transaction, category: &Category) -> laravel::Result<()> {
    for row in [transaction, &reloaded(transaction).await?] {
        assert_eq!(row.category_id, Some(category.id));
        assert_eq!(row.category_source, Some(CategorySource::Manual));
        assert_eq!(row.ai_confidence, None);
        assert_eq!(row.categorized_by_rule_id, None);
    }

    Ok(())
}

#[laravel::test]
async fn labels_are_replaced_only_when_sent(app: Application) -> laravel::Result<()> {
    let user = User::factory().onboarded().create().await?;
    let account = manual_account(&user, "EUR").await?;
    let [first, second, third] = [
        create!(Label::factory() { user_id: user.id }).await?,
        create!(Label::factory() { user_id: user.id }).await?,
        create!(Label::factory() { user_id: user.id }).await?,
    ];
    let transaction = manual_transaction(&account, date(2026, 1, 1), -100, "EUR").await?;
    transaction.sync_labels([first.id, second.id]).await?;
    let events = event::fake();

    app.patch(format!("/transactions/{}", transaction.id))
        .acting_as(&user)
        .json(json!({ "notes": "Kept" }))
        .await
        .assert_ok();
    assert_eq!(transaction.label_ids().await?.len(), 2);

    app.patch(format!("/transactions/{}", transaction.id))
        .acting_as(&user)
        .json(json!({ "label_ids": [third.id] }))
        .await
        .assert_ok()
        .assert_json_path("data.labels.0.id", third.id.to_string());
    assert_eq!(transaction.label_ids().await?, [third.id]);
    events.assert_dispatched_times::<TransactionUpdated>(2);

    app.patch(format!("/transactions/{}", transaction.id))
        .acting_as(&user)
        .json(json!({ "label_ids": [] }))
        .await
        .assert_ok();
    assert!(transaction.label_ids().await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn an_edit_that_changes_nothing_dispatches_nothing(app: Application) -> laravel::Result<()> {
    let user = User::factory().onboarded().create().await?;
    let account = manual_account(&user, "EUR").await?;
    let transaction = manual_transaction(&account, date(2026, 1, 1), -100, "EUR").await?;
    let events = event::fake();

    app.patch(format!("/transactions/{}", transaction.id))
        .acting_as(&user)
        .json(json!({ "description": transaction.description }))
        .await
        .assert_ok();

    events.assert_not_dispatched::<TransactionUpdated>();

    Ok(())
}

#[laravel::test]
async fn labels_must_be_the_users_and_not_newly_archived(app: Application) -> laravel::Result<()> {
    let user = User::factory().onboarded().create().await?;
    let other = User::factory().create().await?;
    let account = manual_account(&user, "EUR").await?;
    let foreign = create!(Label::factory() { user_id: other.id }).await?;
    let archived = create!(Label::factory().archived() { user_id: user.id, name: "Old trip" }).await?;
    let transaction = manual_transaction(&account, date(2026, 1, 1), -100, "EUR").await?;

    app.patch(format!("/transactions/{}", transaction.id))
        .acting_as(&user)
        .json(json!({ "label_ids": [foreign.id] }))
        .await
        .assert_unprocessable()
        .assert_invalid(&["label_ids.0"]);
    app.patch(format!("/transactions/{}", transaction.id))
        .acting_as(&user)
        .json(json!({ "label_ids": [archived.id] }))
        .await
        .assert_unprocessable()
        .assert_invalid_messages(&[(
            "label_ids.0",
            "The label “Old trip” is archived, so it cannot be added. Unarchive it first to use it again.",
        )]);

    let mut imported = new_row(&account, "2026-01-01", -100, "EUR");
    imported["source"] = json!("imported");
    imported["label_ids"] = json!([archived.id]);
    app.post("/transactions")
        .acting_as(&user)
        .json(imported)
        .await
        .assert_created();

    transaction.attach_labels([archived.id]).await?;
    app.patch(format!("/transactions/{}", transaction.id))
        .acting_as(&user)
        .json(json!({ "label_ids": [archived.id] }))
        .await
        .assert_ok();

    Ok(())
}

#[laravel::test]
async fn another_users_category_account_or_transaction_is_refused(app: Application) -> laravel::Result<()> {
    let user = User::factory().onboarded().create().await?;
    let other = User::factory().onboarded().create().await?;
    let account = manual_account(&user, "EUR").await?;
    let foreign_account = manual_account(&other, "EUR").await?;
    let foreign_category = create!(Category::factory() { user_id: other.id }).await?;
    let foreign_transaction = manual_transaction(&foreign_account, date(2026, 1, 1), -100, "EUR").await?;
    let transaction = manual_transaction(&account, date(2026, 1, 1), -100, "EUR").await?;

    let mut row = new_row(&foreign_account, "2026-01-01", -100, "EUR");
    row["category_id"] = json!(foreign_category.id);
    app.post("/transactions")
        .acting_as(&user)
        .json(row)
        .await
        .assert_unprocessable()
        .assert_invalid(&["account_id", "category_id"]);
    app.patch(format!("/transactions/{}", transaction.id))
        .acting_as(&user)
        .json(json!({ "category_id": foreign_category.id }))
        .await
        .assert_unprocessable()
        .assert_invalid(&["category_id"]);
    app.patch(format!("/transactions/{}", foreign_transaction.id))
        .acting_as(&user)
        .json(json!({ "notes": "Mine now" }))
        .await
        .assert_forbidden();
    app.delete(format!("/transactions/{}", foreign_transaction.id))
        .acting_as(&user)
        .await
        .assert_forbidden();

    let untouched = reloaded(&foreign_transaction).await?;
    assert_eq!(
        (untouched.is_deleted(), untouched.notes),
        (false, foreign_transaction.notes)
    );

    Ok(())
}

#[laravel::test]
async fn deleting_soft_deletes_and_dispatches_the_event(app: Application) -> laravel::Result<()> {
    let user = User::factory().onboarded().create().await?;
    let account = manual_account(&user, "EUR").await?;
    balance_on(&account, date(2025, 11, 10), 5_000).await?;
    balance_on(&account, date(2025, 11, 11), 5_000).await?;
    let transaction = manual_transaction(&account, date(2025, 11, 10), -1_500, "EUR").await?;
    let events = event::fake();

    app.delete(format!("/transactions/{}", transaction.id))
        .acting_as(&user)
        .json(json!({ "update_balance": "1" }))
        .await
        .assert_ok();

    assert!(reloaded(&transaction).await?.is_deleted());
    assert_eq!(
        balances_of(&account).await?,
        [(date(2025, 11, 10), 6_500), (date(2025, 11, 11), 6_500)]
    );
    events.assert_dispatched_where::<TransactionDeleted>(|event| {
        event.transaction.id == transaction.id && event.transaction.is_deleted()
    });
    app.delete(format!("/transactions/{}", transaction.id))
        .acting_as(&user)
        .await
        .assert_not_found();

    Ok(())
}

#[laravel::test]
async fn required_fields_and_dates_are_validated(app: Application) -> laravel::Result<()> {
    let user = User::factory().onboarded().create().await?;
    let account = manual_account(&user, "EUR").await?;

    app.post("/transactions")
        .acting_as(&user)
        .json(json!({ "external_transaction_id": "a".repeat(256) }))
        .await
        .assert_unprocessable()
        .assert_invalid(&[
            "account_id",
            "description",
            "amount",
            "transaction_date",
            "currency_code",
            "source",
            "external_transaction_id",
        ]);
    app.post("/transactions")
        .acting_as(&user)
        .json(new_row(&account, "202601-01-01", -100, "EUR"))
        .await
        .assert_unprocessable()
        .assert_invalid(&["transaction_date"]);

    Ok(())
}
