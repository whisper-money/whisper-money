//! Interactive Brokers: its Flex client (`InteractiveBrokersTransientErrorTest.php`), syncing an
//! account's daily NAV (`InteractiveBrokersBalanceSyncTest.php`), the sync job over an IB
//! connection, and an empty statement at connect time. IB is faked: no test reaches it.

use crate::support::logs::Logs;
use app::enums::{BankingProvider, BankingSyncTrigger};
use app::jobs::banking::SyncBankingConnectionJob;
use app::models::{Account, AccountBalance, BankingConnection, User};
use app::services::banking::interactive_brokers::{self, FlexStatement, InteractiveBrokersClient};
use app::services::banking::{BankingError, FailedReply};
use app::support::sleep;
use laravel::http::client as http;
use laravel::model::create;
use laravel::testing::prelude::*;
use laravel::time::civil::date;
use serde_json::json;
use tracing::Level;

const SEND_REQUEST: &str = "*SendRequest*";
const GET_STATEMENT: &str = "*GetStatement*";

/// One account of a Flex statement: its id, its daily `(date, total, cash)` and its positions'
/// `(cost basis, fx rate)`.
type StatementAccount<'a> = (&'a str, &'a [(&'a str, f64, f64)], &'a [(f64, f64)]);

fn statement_xml(statements: &[StatementAccount<'_>]) -> String {
    let mut xml = String::new();
    for (account_id, nav, positions) in statements {
        let rows: String = nav
            .iter()
            .map(|(day, total, cash)| {
                format!(r#"<EquitySummaryByReportDateInBase reportDate="{day}" cash="{cash}" total="{total}" />"#)
            })
            .collect();
        let positions: String = positions
            .iter()
            .map(|(cost, rate)| {
                format!(r#"<OpenPosition currency="USD" fxRateToBase="{rate}" costBasisMoney="{cost}" />"#)
            })
            .collect();
        let positions = if positions.is_empty() {
            String::new()
        } else {
            format!("<OpenPositions>{positions}</OpenPositions>")
        };
        xml.push_str(&format!(
            r#"<FlexStatement accountId="{account_id}" fromDate="20250101" toDate="20250115">
<AccountInformation accountId="{account_id}" currency="USD" />
<EquitySummaryInBase>{rows}</EquitySummaryInBase>
{positions}
</FlexStatement>"#
        ));
    }

    format!(
        r#"<FlexQueryResponse queryName="Whisper" type="AF"><FlexStatements count="1">{xml}</FlexStatements></FlexQueryResponse>"#
    )
}

const SEND_REQUEST_XML: &str = "<FlexStatementResponse timestamp=\"20250115;093000\">\n<Status>Success</Status>\n<ReferenceCode>1234567890</ReferenceCode>\n</FlexStatementResponse>";

fn flex_error(code: &str, message: &str) -> String {
    format!(
        "<FlexStatementResponse><Status>Fail</Status><ErrorCode>{code}</ErrorCode><ErrorMessage>{message}</ErrorMessage></FlexStatementResponse>"
    )
}

async fn ib_connection(user: &User) -> laravel::Result<BankingConnection> {
    create!(BankingConnection::factory().api_key_provider(BankingProvider::InteractiveBrokers) { user_id: user.id })
        .await
}

async fn ib_account(user: &User, connection: &BankingConnection, external_id: &str) -> laravel::Result<Account> {
    create!(Account::factory().connected() {
        user_id: user.id,
        banking_connection_id: Some(connection.id),
        external_account_id: Some(external_id.to_owned()),
        currency_code: "USD",
    })
    .await
}

async fn setup() -> laravel::Result<(User, BankingConnection, Account)> {
    let user = User::factory().onboarded().create().await?;
    let connection = ib_connection(&user).await?;
    let account = ib_account(&user, &connection, "U1234567").await?;

    Ok((user, connection, account))
}

async fn fetch() -> Result<FlexStatement, BankingError> {
    InteractiveBrokersClient::new("token", "123456").fetch_statement().await
}

async fn balances_of(account: &Account) -> laravel::Result<Vec<AccountBalance>> {
    AccountBalance::query()
        .filter(AccountBalance::account_id.eq(account.id))
        .order_by(AccountBalance::balance_date)
        .get()
        .await
}

fn raised_status(result: Result<FlexStatement, BankingError>) -> Option<u16> {
    result.err()?.failed_reply().as_ref().map(FailedReply::status)
}

#[laravel::test]
async fn syncs_daily_nav_balances_and_stores_invested_amount_on_the_latest_date(
    _app: Application,
) -> laravel::Result<()> {
    let (_, _, account) = setup().await?;
    let _ib = http::fake().with(SEND_REQUEST, SEND_REQUEST_XML).with(
        GET_STATEMENT,
        statement_xml(&[(
            "U1234567",
            &[("2025-01-14", 9500.0, 500.0), ("2025-01-15", 10000.0, 500.0)],
            &[(8000.0, 1.0), (1000.0, 0.72)],
        )]),
    );

    interactive_brokers::sync_balances(&account, &fetch().await?, true).await?;

    let balances = balances_of(&account).await?;
    assert_eq!(balances.len(), 2);
    // Invested: the cost basis (8000 + 1000 × 0.72) plus the latest day's cash (500).
    assert_eq!(
        (balances[1].balance, balances[1].invested_amount),
        (1_000_000, Some(922_000))
    );
    assert_eq!((balances[0].balance, balances[0].invested_amount), (950_000, None));

    Ok(())
}

#[laravel::test]
async fn parses_the_compact_yyyymmdd_date_format(_app: Application) -> laravel::Result<()> {
    let (_, _, account) = setup().await?;
    let _ib = http::fake().with(SEND_REQUEST, SEND_REQUEST_XML).with(
        GET_STATEMENT,
        statement_xml(&[("U1234567", &[("20250115", 10000.0, 0.0)], &[])]),
    );

    interactive_brokers::sync_balances(&account, &fetch().await?, true).await?;

    assert_eq!(balances_of(&account).await?[0].balance_date, date(2025, 1, 15));

    Ok(())
}

#[laravel::test]
async fn distributes_a_multi_account_statement_to_each_account(_app: Application) -> laravel::Result<()> {
    let user = User::factory().onboarded().create().await?;
    let connection = ib_connection(&user).await?;
    let first = ib_account(&user, &connection, "U1111111").await?;
    let second = ib_account(&user, &connection, "U2222222").await?;
    let _ib = http::fake().with(SEND_REQUEST, SEND_REQUEST_XML).with(
        GET_STATEMENT,
        statement_xml(&[
            ("U1111111", &[("2025-01-15", 10000.0, 0.0)], &[]),
            ("U2222222", &[("2025-01-15", 25000.0, 0.0)], &[]),
        ]),
    );

    let statement = fetch().await?;
    interactive_brokers::sync_balances(&first, &statement, true).await?;
    interactive_brokers::sync_balances(&second, &statement, true).await?;

    assert_eq!(balances_of(&first).await?[0].balance, 1_000_000);
    assert_eq!(balances_of(&second).await?[0].balance, 2_500_000);

    Ok(())
}

#[laravel::test]
async fn subsequent_sync_only_processes_entries_since_the_last_balance_date(_app: Application) -> laravel::Result<()> {
    let (_, _, account) = setup().await?;
    create!(AccountBalance::factory() { account_id: account.id, balance_date: date(2025, 1, 14), balance: 940_000 })
        .await?;
    let _ib = http::fake().with(SEND_REQUEST, SEND_REQUEST_XML).with(
        GET_STATEMENT,
        statement_xml(&[(
            "U1234567",
            &[
                ("2025-01-10", 9000.0, 0.0),
                ("2025-01-14", 9500.0, 0.0),
                ("2025-01-15", 10000.0, 0.0),
            ],
            &[],
        )]),
    );

    interactive_brokers::sync_balances(&account, &fetch().await?, false).await?;

    let balances = balances_of(&account).await?;
    assert_eq!(balances.len(), 2);
    assert_eq!(
        (balances[0].balance_date, balances[0].balance),
        (date(2025, 1, 14), 950_000)
    );

    Ok(())
}

#[laravel::test]
async fn polls_get_statement_while_the_statement_is_still_generating(_app: Application) -> laravel::Result<()> {
    let _sleep = sleep::fake();
    let (_, _, account) = setup().await?;
    let _ib = http::fake().with(SEND_REQUEST, SEND_REQUEST_XML).with(
        GET_STATEMENT,
        http::sequence()
            .push(flex_error(
                "1019",
                "Statement generation in progress. Please try again shortly.",
            ))
            .push(statement_xml(&[("U1234567", &[("2025-01-15", 10000.0, 0.0)], &[])])),
    );

    interactive_brokers::sync_balances(&account, &fetch().await?, true).await?;

    assert_eq!(balances_of(&account).await?[0].balance, 1_000_000);

    Ok(())
}

#[laravel::test]
async fn throws_an_auth_error_for_an_invalid_token(_app: Application) -> laravel::Result<()> {
    let _ib = http::fake().with(SEND_REQUEST, flex_error("1015", "Invalid token has been provided."));

    assert_eq!(raised_status(fetch().await), Some(401));

    Ok(())
}

#[laravel::test]
async fn throws_a_rate_limit_error_when_ib_throttles_the_query(_app: Application) -> laravel::Result<()> {
    let _ib = http::fake().with(
        SEND_REQUEST,
        flex_error("1018", "Too many requests have been made from this token."),
    );

    assert_eq!(raised_status(fetch().await), Some(429));

    Ok(())
}

#[laravel::test]
async fn classifies_an_invalid_or_deleted_query_id_as_an_auth_error(_app: Application) -> laravel::Result<()> {
    let _ib = http::fake().with(
        SEND_REQUEST,
        flex_error("1020", "Invalid request or unable to validate request."),
    );

    assert_eq!(raised_status(fetch().await), Some(401));

    Ok(())
}

#[laravel::test]
async fn skips_nav_rows_that_have_no_total(_app: Application) -> laravel::Result<()> {
    let (_, _, account) = setup().await?;
    let statement = concat!(
        r#"<FlexQueryResponse queryName="Whisper" type="AF"><FlexStatements count="1">"#,
        r#"<FlexStatement accountId="U1234567"><AccountInformation accountId="U1234567" currency="USD" />"#,
        r#"<EquitySummaryInBase>"#,
        r#"<EquitySummaryByReportDateInBase reportDate="20250114" cash="0" />"#,
        r#"<EquitySummaryByReportDateInBase reportDate="20250115" cash="0" total="10000.00" />"#,
        r#"</EquitySummaryInBase></FlexStatement></FlexStatements></FlexQueryResponse>"#,
    );
    let _ib = http::fake()
        .with(SEND_REQUEST, SEND_REQUEST_XML)
        .with(GET_STATEMENT, statement);

    interactive_brokers::sync_balances(&account, &fetch().await?, true).await?;

    let balances = balances_of(&account).await?;
    assert_eq!(balances.len(), 1);
    assert_eq!(balances[0].balance_date, date(2025, 1, 15));

    Ok(())
}

#[laravel::test]
async fn a_timeout_on_send_request_is_reclassified_as_transient(_app: Application) -> laravel::Result<()> {
    let _ib = http::fake().with("*", http::failed_connection());

    let Err(BankingError::Transient(failure)) = fetch().await else {
        panic!("a transient failure");
    };
    assert_eq!(failure.provider.as_deref(), Some("interactivebrokers"));
    assert_eq!(failure.message, "Interactive Brokers did not respond in time.");

    Ok(())
}

#[laravel::test]
async fn a_timeout_on_get_statement_is_reclassified_as_transient(_app: Application) -> laravel::Result<()> {
    let _ib = http::fake()
        .with(SEND_REQUEST, SEND_REQUEST_XML)
        .with(GET_STATEMENT, http::failed_connection());

    let Err(BankingError::Transient(failure)) = fetch().await else {
        panic!("a transient failure");
    };
    assert_eq!(failure.provider.as_deref(), Some("interactivebrokers"));
    assert_eq!(failure.message, "Interactive Brokers did not respond in time.");

    Ok(())
}

#[laravel::test]
async fn a_flex_5xx_is_reclassified_as_transient(_app: Application) -> laravel::Result<()> {
    let _ib = http::fake().with(SEND_REQUEST, http::response().status(503).body("Service Unavailable"));

    let Err(BankingError::Transient(failure)) = fetch().await else {
        panic!("a transient failure");
    };
    assert_eq!(failure.provider.as_deref(), Some("interactivebrokers"));
    assert_eq!(failure.status_code, Some(503));

    Ok(())
}

#[laravel::test]
async fn a_flex_4xx_stays_raw_so_the_sync_job_can_act_on_it(_app: Application) -> laravel::Result<()> {
    let _ib = http::fake().with(SEND_REQUEST, http::response().status(403).body("Forbidden"));

    assert!(matches!(fetch().await, Err(BankingError::Http(_))));

    Ok(())
}

#[laravel::test]
async fn an_ib_timeout_does_not_spend_the_connection_scheduled_retry_budget(app: Application) -> laravel::Result<()> {
    let user = User::factory().onboarded().create().await?;
    let connection = create!(BankingConnection::factory().api_key_provider(BankingProvider::InteractiveBrokers) {
        user_id: user.id,
        consecutive_sync_failures: 1,
    })
    .await?;
    ib_account(&user, &connection, "U1234567").await?;
    let _ib = http::fake().with("*", http::failed_connection());

    app.job(SyncBankingConnectionJob {
        banking_connection: connection.clone(),
        full_sync: false,
        trigger: BankingSyncTrigger::Scheduled,
    })
    .attempt(3)
    .await
    .assert_failed();

    let connection = BankingConnection::query()
        .filter(BankingConnection::id.eq(connection.id))
        .first()
        .await?
        .expect("the connection");
    assert_eq!(connection.consecutive_sync_failures, 1);
    assert_eq!(
        connection.error_message.as_deref(),
        Some("The bank provider is temporarily unavailable. We will try syncing again later.")
    );

    Ok(())
}

#[laravel::test]
async fn interactive_brokers_sync_stores_nav_balances_through_the_real_factory(
    app: Application,
) -> laravel::Result<()> {
    let user = User::factory().onboarded().create().await?;
    let connection = create!(BankingConnection::factory().api_key_provider(BankingProvider::InteractiveBrokers) {
        user_id: user.id,
        last_synced_at: None,
    })
    .await?;
    let account = ib_account(&user, &connection, "U1234567").await?;
    let _ib = http::fake()
        .with(
            SEND_REQUEST,
            "<FlexStatementResponse><Status>Success</Status><ReferenceCode>999</ReferenceCode></FlexStatementResponse>",
        )
        .with(
            GET_STATEMENT,
            statement_xml(&[("U1234567", &[("20250115", 12345.67, 0.0)], &[])]),
        );

    app.job(SyncBankingConnectionJob {
        banking_connection: connection.clone(),
        full_sync: false,
        trigger: BankingSyncTrigger::Scheduled,
    })
    .await
    .assert_succeeded();

    let connection = BankingConnection::query()
        .filter(BankingConnection::id.eq(connection.id))
        .first()
        .await?
        .expect("the connection");
    assert!(connection.last_synced_at.is_some());
    assert_eq!(connection.status, app::enums::BankingConnectionStatus::Active);
    assert_eq!(balances_of(&account).await?[0].balance, 1_234_567);

    Ok(())
}

#[laravel::test]
async fn a_valid_but_empty_flex_statement_returns_422_without_creating_a_connection(
    app: Application,
) -> laravel::Result<()> {
    let user = User::factory().onboarded().create().await?;
    let _ib = http::fake()
        .with(SEND_REQUEST, "<FlexStatementResponse><Status>Success</Status><ReferenceCode>999</ReferenceCode></FlexStatementResponse>")
        .with(GET_STATEMENT, r#"<FlexQueryResponse queryName="Whisper" type="AF"><FlexStatements count="0"></FlexStatements></FlexQueryResponse>"#);
    let logs = Logs::capture();

    app.post("/open-banking/interactive-brokers/connect")
        .acting_as(&user)
        .json(json!({ "token": "flex-token-1234567890", "query_id": "123456" }))
        .await
        .assert_status(422)
        .assert_json_path(
            "message",
            "No accounts found in the Flex statement. Check that your Flex Query includes the NAV section.",
        );

    let connections = BankingConnection::query()
        .filter(BankingConnection::user_id.eq(user.id))
        .count()
        .await?;
    assert_eq!(connections, 0);
    assert!(logs.at(Level::WARN).is_empty());

    Ok(())
}
