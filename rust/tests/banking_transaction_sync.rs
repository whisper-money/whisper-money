//! `TransactionSyncServiceTest.php`: importing an Enable Banking account's transactions. The
//! provider is faked: no test reaches it.

use crate::support::{self, QueryLog};
use app::enums::TransactionSource;
use app::models::concerns::SoftDeletes;
use app::models::{Account, AccountBalance, Bank, BankingConnection, Transaction, User};
use app::services::banking::BankingError;
use app::services::banking::enable_banking::EnableBankingProvider;
use app::services::banking::transaction_sync::{self, SyncWindow};
use app::services::transaction_splitter::{self, Part};
use laravel::http::client as http;
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::time::civil::Date;
use serde_json::{Value, json};

const TRANSACTIONS: &str = "api.enablebanking.com/accounts/ext-123/transactions*";

fn provider() -> EnableBankingProvider {
    EnableBankingProvider::new("test-app-id", support::enable_banking_key())
}

fn page(transactions: Value, continuation_key: Option<&str>) -> http::FakeResponse {
    http::response().json(json!({ "transactions": transactions, "continuation_key": continuation_key }))
}

/// A booked transaction keyed by `id`, as the bank sends one.
fn booked(id: &str, amount: &str, indicator: &str, date: &str, remittance: &str) -> Value {
    json!({
        "transaction_id": id,
        "transaction_amount": { "amount": amount, "currency": "EUR" },
        "credit_debit_indicator": indicator,
        "booking_date": date,
        "remittance_information": [remittance],
    })
}

/// An account synced as `ext-123`, at `bank` when given, through a connection in `country`.
async fn account_at(bank: Option<&str>, country: &str) -> laravel::Result<Account> {
    let user = User::factory().onboarded().create().await?;
    let connection = create!(BankingConnection::factory() { user_id: user.id, aspsp_country: country }).await?;
    let bank_id = match bank {
        Some(name) => Some(
            create!(Bank::factory() { name: name, user_id: Some(user.id) })
                .await?
                .id,
        ),
        None => None,
    };

    create!(Account::factory() {
        user_id: user.id,
        banking_connection_id: Some(connection.id),
        external_account_id: Some("ext-123".to_owned()),
        bank_id: bank_id,
        currency_code: "EUR",
    })
    .await
}

async fn account() -> laravel::Result<Account> {
    account_at(None, "ES").await
}

fn window<'a>(from: &str, to: &'a str) -> SyncWindow<'a> {
    SyncWindow {
        date_from: from.to_owned(),
        date_to: to,
        strategy: None,
        save_daily_balances: true,
        bank_balance_day: None,
        page_budget: usize::MAX,
    }
}

async fn sync(account: &mut Account, from: &str, to: &str) -> laravel::Result<usize> {
    transaction_sync::sync(&provider(), account, window(from, to)).await
}

async fn transactions_of(account: &Account) -> laravel::Result<Vec<Transaction>> {
    Transaction::query()
        .filter(Transaction::account_id.eq(account.id) & Transaction::not_deleted())
        .get()
        .await
}

async fn with_trashed(account: &Account) -> laravel::Result<Vec<Transaction>> {
    Transaction::query()
        .filter(Transaction::account_id.eq(account.id))
        .get()
        .await
}

/// The query string of each request sent, decoded.
fn queries(fake: &http::HttpFake) -> Vec<String> {
    fake.sent()
        .iter()
        .map(|request| {
            request
                .url()
                .split_once('?')
                .map(|(_, query)| query.to_owned())
                .unwrap_or_default()
        })
        .collect()
}

#[laravel::test]
async fn sync_creates_transactions_from_provider_data(_app: Application) -> laravel::Result<()> {
    let mut account = account().await?;
    let fake = http::fake().with(
        TRANSACTIONS,
        page(
            json!([
                booked("txn-001", "50.00", "DBIT", "2025-01-15", "Grocery Store Purchase"),
                booked("txn-002", "1000.00", "CRDT", "2025-01-20", "Salary Payment"),
            ]),
            None,
        ),
    );

    assert_eq!(sync(&mut account, "2025-01-01", "2025-01-31").await?, 2);

    assert_eq!(queries(&fake), ["date_from=2025-01-01&date_to=2025-01-31"]);
    let stored = transactions_of(&account).await?;
    let debit = stored
        .iter()
        .find(|row| row.external_transaction_id.as_deref() == Some("txn-001"))
        .expect("present");
    assert_eq!(debit.amount, -5000);
    assert_eq!(debit.description, "Grocery Store Purchase");
    assert_eq!(debit.source, TransactionSource::EnableBanking);
    assert_eq!(
        debit.raw_data,
        Some(booked(
            "txn-001",
            "50.00",
            "DBIT",
            "2025-01-15",
            "Grocery Store Purchase"
        ))
    );
    let credit = stored
        .iter()
        .find(|row| row.external_transaction_id.as_deref() == Some("txn-002"))
        .expect("present");
    assert_eq!(credit.amount, 100_000);
    assert_eq!(credit.description, "Salary Payment");

    Ok(())
}

#[laravel::test]
async fn sync_deduplicates_by_the_banks_id_whatever_its_case(_app: Application) -> laravel::Result<()> {
    let mut account = account().await?;
    for id in ["txn-001", "ABC-001"] {
        create!(Transaction::factory().enable_banking() {
            user_id: account.user_id,
            account_id: account.id,
            external_transaction_id: Some(id.to_owned()),
        })
        .await?;
    }
    let _fake = http::fake().with(
        TRANSACTIONS,
        page(
            json!([
                booked("txn-001", "50.00", "DBIT", "2025-01-15", "Duplicate Transaction"),
                booked(
                    "abc-001",
                    "50.00",
                    "DBIT",
                    "2025-01-15",
                    "Duplicate with different case"
                ),
                booked("txn-003", "25.00", "DBIT", "2025-01-16", "New Transaction"),
            ]),
            None,
        ),
    );

    assert_eq!(sync(&mut account, "2025-01-01", "2025-01-31").await?, 1);
    assert_eq!(transactions_of(&account).await?.len(), 3);

    Ok(())
}

#[laravel::test]
async fn sync_follows_the_continuation_key_and_dedupes_across_pages(_app: Application) -> laravel::Result<()> {
    let mut account = account().await?;
    let repeated = booked("txn-dup", "50.00", "DBIT", "2025-01-15", "Repeated across pages");
    let fake = http::fake().with(
        TRANSACTIONS,
        http::sequence()
            .push(page(
                json!([booked("txn-001", "10.00", "DBIT", "2025-01-01", "Page 1"), repeated]),
                Some("page2"),
            ))
            .push(page(
                json!([booked("txn-002", "20.00", "CRDT", "2025-01-02", "Page 2"), repeated]),
                None,
            )),
    );

    assert_eq!(sync(&mut account, "2025-01-01", "2025-01-31").await?, 3);

    assert_eq!(
        queries(&fake),
        [
            "date_from=2025-01-01&date_to=2025-01-31",
            "date_from=2025-01-01&date_to=2025-01-31&continuation_key=page2",
        ]
    );
    assert_eq!(transactions_of(&account).await?.len(), 3);

    Ok(())
}

#[laravel::test]
async fn sync_stores_the_counterparties_and_names_a_transaction_after_its_creditor(
    _app: Application,
) -> laravel::Result<()> {
    let mut account = account().await?;
    let _fake = http::fake().with(
        TRANSACTIONS,
        page(
            json!([{
                "transaction_id": "txn-001",
                "transaction_amount": { "amount": "99.99", "currency": "EUR" },
                "credit_debit_indicator": "DBIT",
                "booking_date": "2025-01-15",
                "remittance_information": [],
                "creditor": { "name": "Amazon EU" },
                "debtor": { "name": "Victor Falcon" },
            }]),
            None,
        ),
    );

    sync(&mut account, "2025-01-01", "2025-01-31").await?;

    let stored = transactions_of(&account).await?;
    assert_eq!(stored[0].description, "Amazon EU");
    assert_eq!(stored[0].creditor_name.as_deref(), Some("Amazon EU"));
    assert_eq!(stored[0].debtor_name.as_deref(), Some("Victor Falcon"));

    Ok(())
}

/// A booked transaction the bank reports `balance` after.
fn with_balance(id: &str, amount: &str, indicator: &str, date: &str, balance: &str) -> Value {
    let mut transaction = booked(id, amount, indicator, date, id);
    transaction["balance_after_transaction"] = json!({ "amount": balance, "currency": "EUR" });
    transaction
}

async fn balances_of(account: &Account) -> laravel::Result<Vec<(String, i64, bool)>> {
    Ok(AccountBalance::query()
        .filter(AccountBalance::account_id.eq(account.id))
        .order_by(AccountBalance::balance_date.asc())
        .get()
        .await?
        .into_iter()
        .map(|balance| (balance.balance_date.to_string(), balance.balance, balance.derived))
        .collect())
}

/// Two days of an account at 1000.00: the 15th spends 50 and 30, the 20th is paid 1000 and spends 5.
fn two_days_oldest_first() -> Vec<Value> {
    vec![
        with_balance("txn-001", "50.00", "DBIT", "2025-01-15", "950.00"),
        with_balance("txn-002", "30.00", "DBIT", "2025-01-15", "920.00"),
        with_balance("txn-003", "1000.00", "CRDT", "2025-01-20", "1920.00"),
        with_balance("txn-004", "5.00", "DBIT", "2025-01-20", "1915.00"),
        booked("txn-005", "5.00", "DBIT", "2025-01-21", "No balance"),
    ]
}

const TWO_CLOSINGS: [(&str, i64, bool); 2] = [("2025-01-15", 92_000, false), ("2025-01-20", 191_500, false)];

fn owned(expected: &[(&str, i64, bool)]) -> Vec<(String, i64, bool)> {
    expected
        .iter()
        .map(|(day, balance, derived)| ((*day).to_owned(), *balance, *derived))
        .collect()
}

#[laravel::test]
async fn sync_keeps_the_balance_each_day_closed_on_when_the_bank_lists_oldest_first(
    _app: Application,
) -> laravel::Result<()> {
    let mut account = account().await?;
    // A day the balance walk had filled in: the bank's figure replaces it, and is the bank's word.
    create!(AccountBalance::factory().derived() {
        account_id: account.id,
        balance_date: "2025-01-20".parse::<Date>().expect("a date"),
        balance: 1,
    })
    .await?;
    let _fake = http::fake().with(TRANSACTIONS, page(json!(two_days_oldest_first()), None));

    sync(&mut account, "2025-01-01", "2025-01-31").await?;

    assert_eq!(balances_of(&account).await?, owned(&TWO_CLOSINGS));

    Ok(())
}

#[laravel::test]
async fn sync_keeps_the_balance_each_day_closed_on_when_the_bank_lists_newest_first(
    _app: Application,
) -> laravel::Result<()> {
    let mut account = account().await?;
    let mut newest_first = two_days_oldest_first();
    newest_first.reverse();
    let _fake = http::fake().with(TRANSACTIONS, page(json!(newest_first), None));

    sync(&mut account, "2025-01-01", "2025-01-31").await?;

    assert_eq!(balances_of(&account).await?, owned(&TWO_CLOSINGS));

    Ok(())
}

#[laravel::test]
async fn sync_keeps_the_balance_each_day_closed_on_when_a_day_spans_two_pages(
    _app: Application,
) -> laravel::Result<()> {
    let mut account = account().await?;
    let mut newest_first = two_days_oldest_first();
    newest_first.reverse();
    let second_page = newest_first.split_off(2);
    let _fake = http::fake().with(
        TRANSACTIONS,
        http::sequence()
            .push(page(json!(newest_first), Some("next")))
            .push(page(json!(second_page), None)),
    );

    sync(&mut account, "2025-01-01", "2025-01-31").await?;

    assert_eq!(balances_of(&account).await?, owned(&TWO_CLOSINGS));

    Ok(())
}

#[laravel::test]
async fn sync_closes_a_day_whose_movements_cancel_out_by_the_order_the_other_days_show(
    _app: Application,
) -> laravel::Result<()> {
    let mut account = account().await?;
    // Newest first. The 16th is refunded what it was charged: listed alone it could close on
    // either balance.
    let _fake = http::fake().with(
        TRANSACTIONS,
        page(
            json!([
                with_balance("txn-004", "10.00", "CRDT", "2025-01-16", "920.00"),
                with_balance("txn-003", "10.00", "DBIT", "2025-01-16", "910.00"),
                with_balance("txn-002", "30.00", "DBIT", "2025-01-15", "920.00"),
                with_balance("txn-001", "50.00", "DBIT", "2025-01-15", "950.00"),
            ]),
            None,
        ),
    );

    sync(&mut account, "2025-01-01", "2025-01-31").await?;

    assert_eq!(
        balances_of(&account).await?,
        owned(&[("2025-01-15", 92_000, false), ("2025-01-16", 92_000, false)])
    );

    Ok(())
}

#[laravel::test]
async fn sync_counts_each_settled_transaction_once_however_often_the_bank_lists_it(
    _app: Application,
) -> laravel::Result<()> {
    let mut account = account().await?;
    let mut newest_first = two_days_oldest_first();
    newest_first.reverse();
    let mut pending = with_balance("txn-pending", "99.00", "DBIT", "2025-01-20", "1816.00");
    pending["status"] = json!("PDNG");
    // The second page lists the first page's last transaction again, next to a pending one; then
    // the bank refuses the window, and the narrower retry lists everything once more.
    let first_page = json!([pending, newest_first[0], newest_first[1], newest_first[2]]);
    let second_page = json!([newest_first[2], newest_first[3], newest_first[4]]);
    let _fake = http::fake().with(
        TRANSACTIONS,
        http::sequence()
            .push(page(first_page, Some("next")))
            .push(page(second_page, Some("more")))
            .push(
                http::response()
                    .status(422)
                    .json(json!({ "message": "Wrong transactions period requested" })),
            )
            .push(page(json!(newest_first), None)),
    );

    sync(&mut account, "2024-01-01", "2025-01-31").await?;

    assert_eq!(balances_of(&account).await?, owned(&TWO_CLOSINGS));

    Ok(())
}

#[laravel::test]
async fn sync_leaves_alone_the_day_this_run_stored_the_banks_own_balance_on(_app: Application) -> laravel::Result<()> {
    let mut account = account().await?;
    create!(AccountBalance::factory() {
        account_id: account.id,
        balance_date: "2025-01-20".parse::<Date>().expect("a date"),
        balance: 192_000,
    })
    .await?;
    let _fake = http::fake().with(TRANSACTIONS, page(json!(two_days_oldest_first()), None));
    let window = SyncWindow {
        bank_balance_day: Some("2025-01-20".parse::<Date>().expect("a date")),
        ..window("2025-01-01", "2025-01-31")
    };

    transaction_sync::sync(&provider(), &mut account, window).await?;

    assert_eq!(
        balances_of(&account).await?,
        owned(&[("2025-01-15", 92_000, false), ("2025-01-20", 192_000, false)])
    );

    Ok(())
}

#[laravel::test]
async fn sync_does_not_recreate_a_deleted_transaction(_app: Application) -> laravel::Result<()> {
    let mut account = account().await?;
    let mut deleted = create!(Transaction::factory().enable_banking() {
        user_id: account.user_id,
        account_id: account.id,
        external_transaction_id: Some("txn-001".to_owned()),
    })
    .await?;
    update!(deleted {
        deleted_at: Some(laravel::now().timestamp())
    })
    .await?;
    let fingerprinted = json!({
        "transaction_amount": { "amount": "12.34", "currency": "EUR" },
        "credit_debit_indicator": "DBIT",
        "booking_date": "2025-01-12",
        "creditor": { "name": "Acme" },
        "remittance_information": ["Item"],
    });
    let _fake = http::fake().with(
        TRANSACTIONS,
        http::sequence()
            .push(page(
                json!([
                    booked("txn-001", "50.00", "DBIT", "2025-01-15", "Grocery Store Purchase"),
                    fingerprinted
                ]),
                None,
            ))
            .push(page(json!([fingerprinted]), None)),
    );

    assert_eq!(sync(&mut account, "2025-01-01", "2025-01-31").await?, 1);
    let mut imported = transactions_of(&account).await?.remove(0);
    update!(imported {
        deleted_at: Some(laravel::now().timestamp())
    })
    .await?;
    assert_eq!(sync(&mut account, "2025-01-01", "2025-01-31").await?, 0);

    let rows = with_trashed(&account).await?;
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().all(|row| row.deleted_at.is_some()));

    Ok(())
}

#[laravel::test]
async fn sync_skips_an_account_it_does_not_key(_app: Application) -> laravel::Result<()> {
    let mut account = account().await?;
    account.external_account_id = None;
    let fake = http::fake();

    assert_eq!(sync(&mut account, "2025-01-01", "2025-01-31").await?, 0);

    fake.assert_nothing_sent();

    Ok(())
}

#[laravel::test]
async fn sync_formats_bbva_descriptions_only(_app: Application) -> laravel::Result<()> {
    for (bank, expected, original) in [
        (
            "BBVA",
            "Adeudo de Endesa / Pago de Adeudo Directo SEPA",
            Some("ADEUDO DE ENDESA // PAGO DE ADEUDO DIRECTO SEPA"),
        ),
        ("ING", "ADEUDO DE ENDESA // PAGO DE ADEUDO DIRECTO SEPA", None),
    ] {
        let mut account = account_at(Some(bank), "ES").await?;
        let _fake = http::fake().with(
            TRANSACTIONS,
            page(
                json!([booked(
                    "txn-001",
                    "50.00",
                    "DBIT",
                    "2025-01-15",
                    "ADEUDO DE ENDESA // PAGO DE ADEUDO DIRECTO SEPA"
                )]),
                None,
            ),
        );

        sync(&mut account, "2025-01-01", "2025-01-31").await?;

        let stored = transactions_of(&account).await?;
        assert_eq!(stored[0].description, expected, "{bank}");
        assert_eq!(stored[0].original_description.as_deref(), original, "{bank}");
    }

    Ok(())
}

#[laravel::test]
async fn sync_deduplicates_a_transaction_without_an_id_by_its_fingerprint(_app: Application) -> laravel::Result<()> {
    let mut account = account().await?;
    let payload = json!({
        "transaction_amount": { "amount": "59.61", "currency": "USD" },
        "credit_debit_indicator": "DBIT",
        "booking_date": "2025-05-12",
        "creditor": { "name": "MoonPay*Phantom 2880" },
        "bank_transaction_code": { "code": "CCRD", "sub_code": "POSD" },
        "debtor_account": { "other": { "identification": "487104XXXXXX1158" } },
        "remittance_information": [],
    });
    let _fake = http::fake().with(TRANSACTIONS, page(json!([payload]), None));

    assert_eq!(sync(&mut account, "2025-05-01", "2025-05-31").await?, 1);
    assert_eq!(sync(&mut account, "2025-05-01", "2025-05-31").await?, 0);

    let stored = transactions_of(&account).await?;
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].external_transaction_id, None);
    assert!(
        stored[0]
            .dedup_fingerprint
            .as_deref()
            .is_some_and(|key| key.starts_with("fp_"))
    );

    Ok(())
}

#[laravel::test]
async fn sync_leaves_a_manual_transaction_alone(_app: Application) -> laravel::Result<()> {
    let mut account = account().await?;
    let manual = create!(Transaction::factory() {
        user_id: account.user_id,
        account_id: account.id,
        description: "Cash tip the bank never sees",
        amount: -1_000,
        source: TransactionSource::ManuallyCreated,
    })
    .await?;
    let _fake = http::fake().with(
        TRANSACTIONS,
        page(
            json!([booked("bank-1", "25.00", "DBIT", "2025-05-12", "Supermarket")]),
            None,
        ),
    );

    assert_eq!(sync(&mut account, "2025-05-01", "2025-05-31").await?, 1);

    let stored = transactions_of(&account).await?;
    assert_eq!(stored.len(), 2);
    let kept = stored.iter().find(|row| row.id == manual.id).expect("present");
    assert_eq!(
        (kept.description.as_str(), kept.amount),
        ("Cash tip the bank never sees", -1_000)
    );

    Ok(())
}

#[laravel::test]
async fn sync_does_not_fail_when_the_bank_later_ids_a_fingerprinted_transaction(
    _app: Application,
) -> laravel::Result<()> {
    let mut account = account().await?;
    let base = json!({
        "transaction_amount": { "amount": "50.00", "currency": "EUR" },
        "credit_debit_indicator": "DBIT",
        "booking_date": "2025-05-12",
        "creditor": { "name": "Acme" },
        "bank_transaction_code": { "code": "PMNT", "sub_code": "XBCT" },
        "remittance_information": ["Coffee"],
    });
    let mut identified = base.clone();
    identified["transaction_id"] = json!("real-id-123");
    let _fake = http::fake().with(
        TRANSACTIONS,
        http::sequence()
            .push(page(json!([base]), None))
            .push(page(json!([identified]), None)),
    );

    assert_eq!(sync(&mut account, "2025-05-01", "2025-05-31").await?, 1);
    sync(&mut account, "2025-05-01", "2025-05-31").await?;

    assert!(transactions_of(&account).await?.len() <= 2);

    Ok(())
}

#[laravel::test]
async fn sync_narrows_a_refused_window_and_gives_up_past_the_narrowest(_app: Application) -> laravel::Result<()> {
    let refused = || {
        http::response()
            .status(422)
            .json(json!({ "message": "Wrong transactions period requested" }))
    };

    // Refused once: the widest step (90 days before the end) is asked for, without the strategy.
    let mut account = account().await?;
    let fake = http::fake().with(
        TRANSACTIONS,
        http::sequence().push(refused()).push(page(
            json!([booked(
                "txn-001",
                "50.00",
                "DBIT",
                "2026-04-15",
                "Grocery Store Purchase"
            )]),
            None,
        )),
    );
    let mut longest = window("2026-04-06", "2026-07-07");
    longest.strategy = Some("longest");
    longest.save_daily_balances = false;
    assert_eq!(transaction_sync::sync(&provider(), &mut account, longest).await?, 1);
    assert_eq!(
        queries(&fake),
        [
            "date_from=2026-04-06&date_to=2026-07-07&strategy=longest",
            "date_from=2026-04-08&date_to=2026-07-07",
        ]
    );

    // Refused every time: the first attempt and one per step, then the refusal is the answer.
    let mut account = account_at(None, "ES").await?;
    let fake = http::fake().with(TRANSACTIONS, refused());
    let error = sync(&mut account, "2026-04-06", "2026-07-07")
        .await
        .expect_err("a failure");
    assert!(matches!(error.downcast_ref(), Some(BankingError::WrongPeriod(_))));
    assert_eq!(fake.sent().len(), 4);

    // Already narrower than every step: refused once, not retried.
    let mut account = account_at(None, "ES").await?;
    let fake = http::fake().with(TRANSACTIONS, refused());
    let error = sync(&mut account, "2026-07-04", "2026-07-07")
        .await
        .expect_err("a failure");
    assert!(matches!(error.downcast_ref(), Some(BankingError::WrongPeriod(_))));
    assert_eq!(fake.sent().len(), 1);

    Ok(())
}

#[laravel::test]
async fn sync_retries_a_year_wide_window_a_connector_refuses_opaquely_once(_app: Application) -> laravel::Result<()> {
    let opaque = || {
        http::response().status(400).json(json!({
            "code": 400,
            "message": "Error interacting with ASPSP",
            "detail": "Unknown error",
            "error": "ASPSP_ERROR",
        }))
    };
    let mut year = window("2025-07-07", "2026-07-07");
    year.strategy = Some("longest");
    year.save_daily_balances = false;

    // The narrowed window is served.
    let mut account = account().await?;
    let fake = http::fake().with(
        TRANSACTIONS,
        http::sequence().push(opaque()).push(page(
            json!([booked("txn-001", "50.00", "DBIT", "2026-05-15", "Renta 4 fee")]),
            None,
        )),
    );
    assert_eq!(
        transaction_sync::sync(&provider(), &mut account, year.clone()).await?,
        1
    );
    assert_eq!(queries(&fake)[1], "date_from=2026-04-08&date_to=2026-07-07");

    // The connector keeps failing: one narrowed retry, then the failure is transient.
    let mut account = account_at(None, "ES").await?;
    let fake = http::fake().with(TRANSACTIONS, opaque());
    let error = transaction_sync::sync(&provider(), &mut account, year)
        .await
        .expect_err("a failure");
    assert!(matches!(error.downcast_ref(), Some(BankingError::Transient(_))));
    assert_eq!(fake.sent().len(), 2);

    Ok(())
}

#[laravel::test]
async fn sync_dedupes_what_banks_with_unstable_ids_send_again(_app: Application) -> laravel::Result<()> {
    // N26's settled copy of a card payment it first sent un-posted, with a new reference.
    let pending = json!({
        "entry_reference": "95d1119e-92d2-11f1-a38e-4d2ca6090c88",
        "transaction_amount": { "amount": "13.80", "currency": "EUR" },
        "credit_debit_indicator": "DBIT",
        "booking_date": "2026-08-08",
        "status": "BOOK",
        "creditor": { "name": "EL QUEMAITO" },
        "bank_transaction_code": { "code": "MCRD", "sub_code": "UPCT" },
        "remittance_information": ["EL QUEMAITO"],
    });
    let mut settled = pending.clone();
    settled["entry_reference"] = json!("95d11175-92d2-11f1-822e-49adef1560a6");
    settled["bank_transaction_code"] = json!({ "code": "CCRD", "sub_code": "POSD" });
    // Bankinter Portugal's refetch of a booked purchase, with a new reference.
    let first_fetch = json!({
        "transaction_id": null,
        "entry_reference": "000000000000777TAB040033469143",
        "transaction_amount": { "amount": "23.45", "currency": "EUR" },
        "credit_debit_indicator": "DBIT",
        "booking_date": "2026-08-08",
        "value_date": "2026-08-08",
        "status": "BOOK",
        "remittance_information": ["COMPRA CONTINENTE LISBOA"],
    });
    let mut second_fetch = first_fetch.clone();
    second_fetch["entry_reference"] = json!("000000000000777TAB040033472126");

    for (bank, country, first, again) in [
        ("N26", "DE", pending, settled),
        ("Bankinter", "PT", first_fetch, second_fetch),
    ] {
        let mut account = account_at(Some(bank), country).await?;
        let _fake = http::fake().with(
            TRANSACTIONS,
            http::sequence()
                .push(page(json!([first]), None))
                .push(page(json!([again]), None)),
        );

        assert_eq!(sync(&mut account, "2026-08-06", "2026-08-10").await?, 1, "{bank}");
        assert_eq!(sync(&mut account, "2026-08-06", "2026-08-10").await?, 0, "{bank}");
        assert_eq!(transactions_of(&account).await?.len(), 1, "{bank}");
    }

    Ok(())
}

#[laravel::test]
async fn sync_imports_only_what_has_settled(_app: Application) -> laravel::Result<()> {
    for status in [
        Some("PDNG"),
        Some("HOLD"),
        Some("SCHD"),
        Some("CNCL"),
        Some("RJCT"),
        Some("BOOK"),
        Some("OTHR"),
        None,
    ] {
        let mut account = account().await?;
        let mut payload = booked("txn-1", "50.00", "DBIT", "2025-01-15", "Purchase");
        if let Some(status) = status {
            payload["status"] = json!(status);
        }
        let _fake = http::fake().with(TRANSACTIONS, page(json!([payload]), None));

        let settled = matches!(status, Some("BOOK" | "OTHR") | None);
        assert_eq!(
            sync(&mut account, "2025-01-01", "2025-01-31").await?,
            usize::from(settled),
            "{status:?}"
        );
        assert_eq!(
            transactions_of(&account).await?.len(),
            usize::from(settled),
            "{status:?}"
        );
    }

    Ok(())
}

#[laravel::test]
async fn sync_waits_for_the_booked_copy_of_a_pending_purchase(_app: Application) -> laravel::Result<()> {
    let mut account = account().await?;
    let pending = json!({
        "entry_reference": "hold-ref-1",
        "transaction_amount": { "amount": "13.80", "currency": "EUR" },
        "credit_debit_indicator": "DBIT",
        "booking_date": "2026-08-20",
        "status": "PDNG",
        "creditor": { "name": "GITHUB" },
        "remittance_information": ["VISA Debitkartenumsatz vom 20.08.2026 GITHUB"],
    });
    let settled = json!({
        "entry_reference": "settled-ref-1",
        "transaction_amount": { "amount": "13.82", "currency": "EUR" },
        "credit_debit_indicator": "DBIT",
        "booking_date": "2026-08-21",
        "status": "BOOK",
        "creditor": { "name": "GITHUB INC" },
        "remittance_information": ["Debitk. GITHUB +18774484820 US"],
    });
    let _fake = http::fake().with(
        TRANSACTIONS,
        http::sequence()
            .push(page(json!([pending]), None))
            .push(page(json!([settled]), None)),
    );

    assert_eq!(sync(&mut account, "2026-08-18", "2026-08-22").await?, 0);
    assert_eq!(sync(&mut account, "2026-08-18", "2026-08-22").await?, 1);

    let stored = transactions_of(&account).await?;
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].amount, -1382);
    assert_eq!(
        stored[0].raw_data.as_ref().map(|data| data["status"].clone()),
        Some(json!("BOOK"))
    );

    Ok(())
}

#[laravel::test]
async fn sync_does_not_recreate_a_transaction_the_user_split(_app: Application) -> laravel::Result<()> {
    let mut account = account().await?;
    let payload = json!({
        "transaction_id": "txn-001",
        "transaction_amount": { "amount": "53.40", "currency": "EUR" },
        "credit_debit_indicator": "DBIT",
        "booking_date": "2025-05-12",
        "creditor": { "name": "Amazon" },
        "remittance_information": ["Order"],
    });
    let _fake = http::fake().with(TRANSACTIONS, page(json!([payload]), None));

    sync(&mut account, "2025-05-01", "2025-05-31").await?;
    let parent = transactions_of(&account).await?.remove(0);
    let part = |amount| Part {
        amount,
        category_id: None,
        label_ids: Vec::new(),
    };
    transaction_splitter::split(&parent, &[part(-3490), part(-1850)]).await?;

    assert_eq!(sync(&mut account, "2025-05-01", "2025-05-31").await?, 0);

    let mut amounts: Vec<i64> = transactions_of(&account).await?.iter().map(|row| row.amount).collect();
    amounts.sort_unstable();
    assert_eq!(amounts, [-3490, -1850]);
    let parent = Transaction::query()
        .filter(Transaction::id.eq(parent.id))
        .first()
        .await?
        .expect("present");
    assert!(parent.deleted_at.is_some());

    Ok(())
}

#[laravel::test]
async fn sync_checks_for_duplicates_once_per_run_whatever_the_batch_size(_app: Application) -> laravel::Result<()> {
    let mut account = account().await?;
    let transactions: Vec<Value> = (1..=6)
        .map(|n| {
            booked(
                &format!("txn-{n}"),
                "10.00",
                "DBIT",
                "2025-01-15",
                &format!("Purchase {n}"),
            )
        })
        .collect();
    let _bank = http::fake().with(TRANSACTIONS, page(json!(transactions), None));
    let queries = QueryLog::start();

    assert_eq!(sync(&mut account, "2025-01-01", "2025-01-31").await?, 6);

    // Either all the keys read at once or a probe for one of them: a query that only lists the
    // column among a transaction's is no lookup.
    let lookups: Vec<String> = queries
        .take()
        .into_iter()
        .map(|sql| sql.to_lowercase())
        .filter(|sql| {
            let probes = sql
                .split_once(" where ")
                .is_some_and(|(_, filters)| filters.contains("dedup_fingerprint"));

            sql.starts_with("select `dedup_fingerprint`") || (sql.starts_with("select") && probes)
        })
        .collect();
    assert_eq!(lookups.len(), 1, "{lookups:?}");

    Ok(())
}

/// `budgetedAccount()` with a marker: a run the page budget cut short stopped at `date`.
async fn account_owing_history_before(date: &str) -> laravel::Result<Account> {
    let mut account = account().await?;
    update!(account {
        transactions_paginate_before: Some(date.parse::<Date>()?)
    })
    .await?;

    Ok(account)
}

async fn sync_with_budget(account: &mut Account, page_budget: usize) -> laravel::Result<usize> {
    let window = SyncWindow {
        page_budget,
        ..window("2025-08-21", "2026-06-03")
    };

    transaction_sync::sync(&provider(), account, window).await
}

async fn marker(account: &Account) -> laravel::Result<Option<String>> {
    Ok(Account::find(account.id)
        .await?
        .expect("the account")
        .transactions_paginate_before
        .map(|date| date.to_string()))
}

#[laravel::test]
async fn a_cut_short_run_that_reached_nothing_older_steps_over_the_day(_app: Application) -> laravel::Result<()> {
    let mut account = account_owing_history_before("2026-06-03").await?;
    // The one page allowed is dated on the window's own last day: resuming there would ask for the
    // same page every run and never reach the history behind it.
    let bank = http::fake().with(
        TRANSACTIONS,
        page(
            json!([booked("txn-1", "10.00", "DBIT", "2026-06-03", "Page 1")]),
            Some("key-1"),
        ),
    );

    sync_with_budget(&mut account, 1).await?;

    assert_eq!(bank.sent().len(), 1);
    assert_eq!(marker(&account).await?.as_deref(), Some("2026-06-02"));

    Ok(())
}

#[laravel::test]
async fn a_cut_short_run_over_an_empty_window_owes_no_more_history(_app: Application) -> laravel::Result<()> {
    let mut account = account_owing_history_before("2026-06-03").await?;
    let bank = http::fake().with(TRANSACTIONS, page(json!([]), Some("more")));

    sync_with_budget(&mut account, 2).await?;

    assert_eq!(bank.sent().len(), 2);
    assert_eq!(marker(&account).await?, None);

    Ok(())
}

#[laravel::test]
async fn a_run_that_resumes_a_marker_and_imports_nothing_gives_up_on_it(_app: Application) -> laravel::Result<()> {
    let mut account = account_owing_history_before("2026-06-03").await?;
    // Held already, so every page is a duplicate, while nothing held is older than the marker: the
    // frontier alone would look like progress worth another run.
    create!(Transaction::factory().enable_banking() {
        user_id: account.user_id,
        account_id: account.id,
        transaction_date: "2026-06-03".parse::<Date>()?,
        external_transaction_id: Some("known".to_owned()),
    })
    .await?;
    let bank = http::fake().with(
        TRANSACTIONS,
        page(
            json!([booked("known", "10.00", "DBIT", "2026-06-02", "Known")]),
            Some("more"),
        ),
    );

    assert_eq!(sync_with_budget(&mut account, 2).await?, 0);

    assert_eq!(bank.sent().len(), 2);
    assert_eq!(marker(&account).await?, None);

    Ok(())
}
