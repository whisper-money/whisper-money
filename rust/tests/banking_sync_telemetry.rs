//! `BankingSyncTelemetryTest.php`: what a bank sync says of itself in the logs and in the
//! connection's history. The bank is faked over HTTP: no test reaches it.

use app::enums::{BankingConnectionStatus, BankingSyncLogStatus, BankingSyncTrigger};
use app::jobs::banking::SyncBankingConnectionJob;
use app::models::{Account, BankingConnection, BankingSyncLog, User};
use laravel::http::client::{self as http, HttpFake};
use laravel::mail;
use laravel::model::create;
use laravel::testing::prelude::*;
use laravel::time::{Timestamp, ToSpan};
use serde_json::{Value, json};
use tracing::Level;

use crate::support;
use crate::support::logs::{Logged, Logs};

const IBAN: &str = "DE89370400440532013000";
const BACKING_OFF: &str = "Banking connection rate limited, backing off";

fn with_enable_banking() -> Application {
    support::with_enable_banking(app::testing::configure()).create()
}

fn with_a_queue() -> Application {
    support::with_enable_banking(app::testing::configure())
        .with_env("QUEUE_CONNECTION", "database")
        .create()
}

/// A Trade Republic connection that has synced before, with accounts `ext-1`, `ext-2`…
async fn connection(accounts: usize) -> laravel::Result<BankingConnection> {
    let user = User::factory().onboarded().create().await?;
    let connection = create!(BankingConnection::factory() {
        user_id: user.id,
        aspsp_name: "Trade Republic",
        aspsp_country: "DE",
        last_synced_at: laravel::now().timestamp() - 24.hours(),
        consecutive_sync_failures: 0,
    })
    .await?;
    for number in 1..=accounts {
        create!(Account::factory().connected() {
            user_id: user.id,
            banking_connection_id: Some(connection.id),
            external_account_id: Some(format!("ext-{number}")),
            currency_code: "EUR",
        })
        .await?;
    }

    Ok(connection)
}

fn two_transactions() -> Value {
    let today = laravel::now().date().to_string();
    let transaction = |number: u8| {
        json!({
            "transaction_id": format!("txn-{number}"),
            "transaction_amount": { "amount": "10.00", "currency": "EUR" },
            "credit_debit_indicator": "DBIT",
            "booking_date": today,
            "remittance_information": ["Coffee"],
        })
    };

    json!({ "transactions": [transaction(1), transaction(2)], "continuation_key": null })
}

/// A bank that serves everything but the transactions of `limited`, which it rate limits.
fn limiting_transactions(limited: &str, message: &str) -> HttpFake {
    http::fake()
        .with(
            &format!("api.enablebanking.com/accounts/{limited}/transactions*"),
            http::response()
                .status(429)
                .json(json!({ "code": 429, "message": message })),
        )
        .with("api.enablebanking.com/accounts/*/transactions*", two_transactions())
        .with("api.enablebanking.com/accounts/*/balances*", json!({ "balances": [] }))
}

/// Runs the sync on its last attempt, when a failure is logged. A rate limit doesn't fail it.
async fn run(app: &Application, connection: &BankingConnection) {
    app.job(SyncBankingConnectionJob {
        banking_connection: connection.clone(),
        full_sync: false,
        trigger: BankingSyncTrigger::Scheduled,
        psu_headers: None,
    })
    .attempt(2)
    .await
    .assert_succeeded();
}

/// The one line logged with this message.
fn line(logs: &Logs, message: &str) -> Logged {
    let mut lines: Vec<_> = [Level::ERROR, Level::WARN, Level::INFO]
        .into_iter()
        .flat_map(|level| logs.at(level))
        .filter(|line| line.field("message") == Some(message))
        .collect();
    assert_eq!(lines.len(), 1, "lines logged as {message:?}");

    lines.remove(0)
}

/// The `context` a line carries, which is JSON.
fn context(line: &Logged) -> Value {
    serde_json::from_str(line.field("context").expect("a context")).expect("a JSON context")
}

async fn history(connection: &BankingConnection) -> laravel::Result<BankingSyncLog> {
    let mut logs = BankingSyncLog::query()
        .filter(BankingSyncLog::banking_connection_id.eq(connection.id))
        .get()
        .await?;
    assert_eq!(logs.len(), 1, "one sync log");

    Ok(logs.remove(0))
}

#[laravel::test(app = with_enable_banking)]
async fn a_rate_limit_on_balances_says_so_in_the_logs_and_still_keeps_the_run(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-10-15T12:00:00Z".parse::<Timestamp>()?);
    let connection = connection(1).await?;
    let _bank = http::fake()
        .with("api.enablebanking.com/accounts/ext-1/transactions*", two_transactions())
        .with(
            "api.enablebanking.com/accounts/ext-1/balances*",
            http::response()
                .status(429)
                .header("Retry-After", "1800")
                .json(json!({ "code": 429, "message": "Maximum daily access exceeded" })),
        );
    let logs = Logs::capture();

    run(&app, &connection).await;

    let failure = line(&logs, "EnableBanking balance sync failed, continuing");
    assert_eq!(failure.field("operation"), Some("balances"));
    assert_eq!(failure.field("status_code"), Some("429"));
    assert_eq!(failure.field("rate_limited"), Some("true"));
    let backoff = line(&logs, BACKING_OFF);
    assert_eq!(backoff.field("operation"), Some("balances"));
    assert_eq!(backoff.field("status_code"), Some("429"));
    assert_eq!(backoff.field("provider_message"), Some("Maximum daily access exceeded"));
    assert_eq!(backoff.field("retry_after"), Some("1800"));
    for line in [&failure, &backoff] {
        assert_eq!(context(line)["aspsp_name"], "Trade Republic");
        assert_eq!(context(line)["aspsp_country"], "DE");
    }

    let connection = connection.fresh().await?.expect("the connection");
    let now = laravel::now().timestamp();
    assert_eq!(connection.last_synced_at, Some(now));
    assert_eq!(connection.rate_limited_until, Some(now + 30.minutes()));
    let history = history(&connection).await?;
    assert_eq!(history.status, BankingSyncLogStatus::Success);
    assert_eq!(
        history.metadata.expect("metadata")["balance_rate_limit"],
        json!({ "retry_after": "1800", "message": "Maximum daily access exceeded" })
    );

    Ok(())
}

#[laravel::test(app = with_enable_banking)]
async fn a_rate_limit_on_transactions_says_so_in_the_log_the_backoff_writes(app: Application) -> laravel::Result<()> {
    let connection = connection(1).await?;
    let _bank = limiting_transactions("ext-1", "Too many requests");
    let logs = Logs::capture();

    run(&app, &connection).await;

    let context = context(&line(&logs, BACKING_OFF));
    assert_eq!(context["operation"], "transactions");
    assert_eq!(context["status_code"], 429);
    assert_eq!(context["aspsp_name"], "Trade Republic");
    assert!(
        context["response_body"]
            .as_str()
            .is_some_and(|body| body.contains("Too many requests"))
    );
    // Nothing told us how long to wait, so the hour is ours, not the bank's.
    assert_eq!(context["rate_limit_headers"], json!([]));

    Ok(())
}

#[laravel::test(app = with_enable_banking)]
async fn a_run_killed_by_the_rate_limit_reports_what_it_had_already_imported(app: Application) -> laravel::Result<()> {
    let connection = connection(2).await?;
    // The accounts sync in id order, and the second one's transactions are refused.
    let second = Account::query()
        .filter(Account::banking_connection_id.eq(Some(connection.id)))
        .order_by(Account::id)
        .get()
        .await?
        .pop()
        .and_then(|account| account.external_account_id)
        .expect("the second account");
    let _bank = limiting_transactions(&second, "Too many requests");
    let logs = Logs::capture();

    run(&app, &connection).await;

    let aborted = line(&logs, "EnableBanking sync aborted mid-run");
    assert_eq!(aborted.field("transactions_synced"), Some("2"));
    assert_eq!(aborted.field("accounts_attempted"), Some("2"));
    assert_eq!(aborted.field("accounts_total"), Some("2"));
    assert_eq!(aborted.field("operation"), Some("transactions"));
    assert_eq!(aborted.field("status_code"), Some("429"));
    assert_eq!(context(&aborted)["aspsp_name"], "Trade Republic");

    Ok(())
}

#[laravel::test(app = with_enable_banking)]
async fn a_successful_payload_never_reaches_the_logs(app: Application) -> laravel::Result<()> {
    let _mails = mail::fake();
    let connection = connection(1).await?;
    let _bank = http::fake()
        .with("api.enablebanking.com/accounts/ext-1/transactions*", two_transactions())
        .with(
            "api.enablebanking.com/accounts/ext-1/balances*",
            json!({ "balances": [{
                "balance_amount": { "amount": "1234.56", "currency": "EUR" },
                "balance_type": "CLBD",
                "reference_date": laravel::now().date().to_string(),
                "account_reference": { "iban": IBAN },
            }] }),
        );
    let logs = Logs::capture();

    run(&app, &connection).await;

    assert_eq!(history(&connection).await?.status, BankingSyncLogStatus::Success);
    for level in [Level::ERROR, Level::WARN, Level::INFO] {
        let logged = format!("{:?}", logs.at(level));
        assert!(!logged.contains(IBAN), "{logged}");
        assert!(!logged.contains("response_body"), "{logged}");
    }

    Ok(())
}

#[laravel::test(app = with_a_queue)]
async fn a_sync_started_from_the_sync_button_is_recorded_as_manual(app: Application) -> laravel::Result<()> {
    let _mails = mail::fake();
    let connection = connection(1).await?;
    let user = User::find(connection.user_id).await?.expect("the user");
    let _bank = http::fake()
        .with("api.enablebanking.com/accounts/*/transactions*", two_transactions())
        .with("api.enablebanking.com/accounts/*/balances*", json!({ "balances": [] }));

    app.post(format!("/settings/connections/{}/sync", connection.id))
        .acting_as(&user)
        .await
        .assert_redirect();
    // The job the button queued, so its trigger is the one that travelled through the payload.
    app.command("queue:work database --stop-when-empty")
        .await
        .assert_successful();

    let history = history(&connection).await?;
    assert_eq!(history.status, BankingSyncLogStatus::Success);
    assert_eq!(history.metadata.expect("metadata")["trigger"], "manual");

    Ok(())
}

#[laravel::test(app = with_enable_banking)]
async fn an_oversized_error_body_is_truncated_before_it_reaches_the_logs(app: Application) -> laravel::Result<()> {
    let connection = connection(1).await?;
    let _bank = limiting_transactions("ext-1", &"x".repeat(5_000));
    let logs = Logs::capture();

    run(&app, &connection).await;

    let context = context(&line(&logs, BACKING_OFF));
    let body = context["response_body"].as_str().expect("the body");
    assert!((500..=510).contains(&body.len()), "{} characters", body.len());

    Ok(())
}

#[laravel::test(app = with_enable_banking)]
async fn a_spent_access_allowance_backs_off_until_the_day_rolls_over(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-10-15T12:00:00Z".parse::<Timestamp>()?);
    for message in [
        "Daily PSU not present consultation limit has been exceeded",
        "Maximum daily access exceeded",
        "[HUB046] Allowed number of accesses exceeded for consent.",
        "Access exceeded",
        "The access on the account has been exceeding the consented multiplicity per day.",
        "CLO03941 - Operación no disponible. Has superado el número máximo de accesos.",
        "CLO03941 - Operació no disponible. Has superat el nombre màxim d’accessos.",
    ] {
        let connection = connection(1).await?;
        let _bank = limiting_transactions("ext-1", message);

        run(&app, &connection).await;

        let connection = connection.fresh().await?.expect("the connection");
        assert_eq!(
            connection.rate_limited_until,
            Some("2026-10-16T00:00:00Z".parse::<Timestamp>()?),
            "{message}"
        );
    }

    Ok(())
}

/// A bank that refuses the transactions for a reason that is neither an outage nor the consent.
fn refusing_bank() -> HttpFake {
    http::fake().with(
        "api.enablebanking.com/*",
        http::response()
            .status(400)
            .json(json!({ "message": "Unsupported request" })),
    )
}

/// `SyncRetryAndLoggingTest.php`, whose 500 no client lets through as it came, in either backend:
/// an outage is transient, and spends no retry.
#[laravel::test(app = with_enable_banking)]
async fn an_error_is_logged_and_spends_a_retry_only_on_the_final_attempt(app: Application) -> laravel::Result<()> {
    let connection = connection(1).await?;
    let _bank = refusing_bank();
    let logs = Logs::capture();
    let sync = |attempt: u32| {
        app.job(SyncBankingConnectionJob {
            banking_connection: connection.clone(),
            full_sync: false,
            trigger: BankingSyncTrigger::Scheduled,
            psu_headers: None,
        })
        .attempt(attempt)
    };
    let failures = || {
        let lines = [Level::ERROR, Level::WARN].into_iter().flat_map(|level| logs.at(level));
        lines
            .filter(|line| line.field("message") == Some("Banking sync failed"))
            .collect::<Vec<_>>()
    };

    sync(1).await.assert_failed();

    let retried = connection.fresh().await?.expect("the connection");
    assert_eq!(retried.status, BankingConnectionStatus::Active);
    assert_eq!(retried.error_message, None);
    assert_eq!(retried.consecutive_sync_failures, 0);
    assert!(failures().is_empty());

    sync(2).await.assert_failed();

    let given_up = connection.fresh().await?.expect("the connection");
    assert_eq!(given_up.status, BankingConnectionStatus::Error);
    assert_eq!(
        given_up.error_message.as_deref(),
        Some("Failed to sync with the provider. Please try again later.")
    );
    assert_eq!(given_up.consecutive_sync_failures, 1);
    let failures = failures();
    assert_eq!(failures.len(), 1);
    assert_eq!(failures[0].level, Level::ERROR);

    Ok(())
}
