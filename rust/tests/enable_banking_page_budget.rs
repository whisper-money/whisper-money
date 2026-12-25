//! `EnableBankingPageBudgetTest.php`: a bank that meters its consents gets a page budget, and the
//! sync job walks its history across runs from the marker a cut-short run leaves. What one run does
//! with a budget is `banking_transaction_sync.rs`'s. The provider is faked: no test reaches it.

use crate::support;
use app::enums::BankingSyncTrigger;
use app::jobs::banking::SyncBankingConnectionJob;
use app::models::concerns::SoftDeletes;
use app::models::{Account, BankingConnection, Transaction, User};
use laravel::http::client::{self as http, HttpFake, Request};
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::time::civil::Date;
use laravel::time::{Timestamp, ToSpan};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicI64, Ordering};

/// The default budget only names Trade Republic: ten pages a run.
const METERED_BANK: &str = "Trade Republic";
const PAGES_PER_RUN: usize = 10;

fn with_enable_banking() -> Application {
    let builder = support::with_enable_banking(app::testing::configure());
    #[cfg(feature = "test-hooks")]
    let builder = app::test_hooks::register(builder, std::sync::Arc::default());

    builder.create()
}

/// `pagingProvider()`: one transaction a page, the first dated `newest` and each a day older than
/// the one before, as Enable Banking pages them. It never runs out unless `last_page` says so.
fn paging_bank(newest: &str, last_page: i64) -> HttpFake {
    let newest: Date = newest.parse().expect("a date");
    let pages = AtomicI64::new(0);

    http::fake()
        .with("api.enablebanking.com/accounts/*/balances", json!({ "balances": [] }))
        .with(
            "api.enablebanking.com/accounts/*/transactions*",
            move |_: &Request| -> Value {
                let page = pages.fetch_add(1, Ordering::Relaxed) + 1;
                json!({
                    "transactions": [{
                        "transaction_id": format!("txn-{page}"),
                        "transaction_amount": { "amount": "10.00", "currency": "EUR" },
                        "credit_debit_indicator": "DBIT",
                        "booking_date": (newest - (page - 1).days()).to_string(),
                        "remittance_information": [format!("Page {page}")],
                    }],
                    "continuation_key": (page < last_page).then(|| format!("key-{page}")),
                })
            },
        )
}

/// A connection to `bank` that has synced before, and its one account, owing the history before
/// `marker` when given.
async fn connection_to(bank: &str, marker: Option<&str>) -> laravel::Result<(BankingConnection, Account)> {
    let user = User::factory().onboarded().create().await?;
    let connection = create!(BankingConnection::factory() {
        user_id: user.id,
        aspsp_name: bank,
        last_synced_at: laravel::now().timestamp() - 24.hours(),
    })
    .await?;
    let mut account = create!(Account::factory().connected() {
        user_id: user.id,
        banking_connection_id: Some(connection.id),
        external_account_id: Some("ext-1".to_owned()),
        currency_code: "EUR",
    })
    .await?;
    if let Some(marker) = marker {
        update!(account {
            transactions_paginate_before: Some(marker.parse::<Date>()?)
        })
        .await?;
    }

    Ok((connection, account))
}

async fn run(app: &Application, connection: &BankingConnection) -> laravel::Result<()> {
    let connection = BankingConnection::query()
        .filter(BankingConnection::id.eq(connection.id))
        .first()
        .await?
        .expect("the connection");
    app.job(SyncBankingConnectionJob {
        banking_connection: connection,
        full_sync: false,
        trigger: BankingSyncTrigger::Scheduled,
        psu_headers: None,
    })
    .await
    .assert_succeeded();

    Ok(())
}

/// The `(date_from, date_to)` of each transactions request.
fn windows(bank: &HttpFake) -> Vec<(String, String)> {
    bank.sent()
        .iter()
        .filter(|request| request.url().contains("/transactions"))
        .map(|request| {
            let url = url::Url::parse(request.url()).expect("a URL");
            let parameter = |name: &str| {
                url.query_pairs()
                    .find(|(key, _)| key == name)
                    .map(|(_, value)| value.into_owned())
                    .unwrap_or_default()
            };

            (parameter("date_from"), parameter("date_to"))
        })
        .collect()
}

fn balance_calls(bank: &HttpFake) -> usize {
    bank.sent()
        .iter()
        .filter(|request| request.url().ends_with("/balances"))
        .count()
}

async fn dates_of(account: &Account) -> laravel::Result<Vec<String>> {
    let mut dates: Vec<String> = Transaction::query()
        .filter(Transaction::account_id.eq(account.id) & Transaction::not_deleted())
        .get()
        .await?
        .iter()
        .map(|transaction| transaction.transaction_date.to_string())
        .collect();
    dates.sort();

    Ok(dates)
}

fn on_the_21st_of_august(app: &Application) -> laravel::Result<()> {
    app.travel_to("2026-08-21T09:00:00Z".parse::<Timestamp>()?);

    Ok(())
}

#[laravel::test(app = with_enable_banking)]
async fn the_page_budget_is_read_per_bank_and_an_unlisted_bank_has_none(app: Application) -> laravel::Result<()> {
    on_the_21st_of_august(&app)?;
    for (name, pages) in [(METERED_BANK, PAGES_PER_RUN), ("Unlisted Bank", 12)] {
        let (connection, _) = connection_to(name, None).await?;
        let bank = paging_bank("2026-06-20", 12);

        run(&app, &connection).await?;

        assert_eq!(windows(&bank).len(), pages, "{name}");
    }

    // A budget the configuration sets replaces the default.
    #[cfg(feature = "test-hooks")]
    {
        let hooks = laravel::resolve::<app::test_hooks::TestState>().await?;
        hooks.set_config(serde_json::from_value(json!({
            "banking.transaction_page_budget": { "default": null, "Metered Bank": 2 },
        }))?);
        for (name, pages) in [("Metered Bank", 2), (METERED_BANK, 12)] {
            let (connection, _) = connection_to(name, None).await?;
            let bank = paging_bank("2026-06-20", 12);

            run(&app, &connection).await?;

            assert_eq!(windows(&bank).len(), pages, "{name}, configured");
        }
    }

    Ok(())
}

#[laravel::test(app = with_enable_banking)]
async fn a_budgeted_bank_walks_its_history_across_runs(app: Application) -> laravel::Result<()> {
    on_the_21st_of_august(&app)?;
    let (connection, account) = connection_to(METERED_BANK, None).await?;
    let bank = paging_bank("2026-06-20", i64::MAX);

    run(&app, &connection).await?;
    run(&app, &connection).await?;

    // The second run picks the history up at the date the first stopped, not at today's watermark,
    // and both reached the balances the pagination used to starve.
    let windows = windows(&bank);
    assert_eq!(windows.len(), 2 * PAGES_PER_RUN);
    assert_eq!(windows[0].1, "2026-08-21");
    assert_eq!(windows[PAGES_PER_RUN].1, "2026-06-11");
    assert_eq!(balance_calls(&bank), 2);
    let dates = dates_of(&account).await?;
    assert_eq!(dates.len(), 2 * PAGES_PER_RUN);
    assert_eq!(dates.first().map(String::as_str), Some("2026-06-01"));
    assert_eq!(dates.last().map(String::as_str), Some("2026-06-20"));

    Ok(())
}

#[laravel::test(app = with_enable_banking)]
async fn a_marker_the_full_window_has_closed_over_is_ignored(app: Application) -> laravel::Result<()> {
    on_the_21st_of_august(&app)?;
    // Written when a year back still reached past it; a year back is now later.
    let (connection, _) = connection_to("Unlisted Bank", Some("2025-08-01")).await?;
    let bank = paging_bank("2026-08-21", 1);

    run(&app, &connection).await?;

    assert_eq!(windows(&bank), [("2025-08-21".to_owned(), "2026-08-21".to_owned())]);

    Ok(())
}

#[laravel::test(app = with_enable_banking)]
async fn a_marker_over_history_the_account_holds_is_dropped(app: Application) -> laravel::Result<()> {
    on_the_21st_of_august(&app)?;
    let (connection, account) = connection_to(METERED_BANK, Some("2026-05-31")).await?;
    // Already synced further back than the marker: resuming there would only ask again for rows the
    // dedup throws away, and keep every recent transaction out while it does.
    create!(Transaction::factory().enable_banking() {
        user_id: account.user_id,
        account_id: account.id,
        transaction_date: "2026-05-01".parse::<Date>()?,
    })
    .await?;
    let bank = paging_bank("2026-08-21", i64::MAX);

    run(&app, &connection).await?;

    let windows = windows(&bank);
    assert_eq!(windows.len(), PAGES_PER_RUN);
    assert_eq!(windows[0].1, "2026-08-21");
    let dates = dates_of(&account).await?;
    assert_eq!(dates.len(), PAGES_PER_RUN + 1, "every page's transaction is stored");
    assert_eq!(dates.last().map(String::as_str), Some("2026-08-21"));
    let marker = Account::find(account.id)
        .await?
        .expect("the account")
        .transactions_paginate_before;
    assert_eq!(marker, None, "the next run asks for the recent window too");

    Ok(())
}
