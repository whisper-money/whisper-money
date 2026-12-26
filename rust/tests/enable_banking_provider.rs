//! `EnableBankingProviderTest.php`: how the client classifies what Enable Banking answers. The
//! provider is faked: no test reaches it.

use crate::support;
use crate::support::logs::Logs;
use app::services::banking::BankingError;
use app::services::banking::enable_banking::EnableBankingProvider;
use laravel::http::client as http;
use laravel::testing::prelude::*;
use serde_json::{Value, json};
use tracing::Level;

fn provider() -> EnableBankingProvider {
    EnableBankingProvider::new("test-app-id", support::enable_banking_key())
}

fn status(code: u16, body: Value) -> http::FakeResponse {
    http::response().status(code).json(body)
}

/// The failure's kind and, for a transient one, its status, provider code and operation.
fn kind(error: &BankingError) -> Value {
    match error {
        BankingError::Transient(failure) => json!([
            "transient",
            failure.status_code,
            failure.provider_code,
            failure.operation,
        ]),
        BankingError::AppAuthentication(failure) => json!(["our credentials", failure.status_code, failure.operation]),
        BankingError::ExpiredSession(_) => json!("expired"),
        BankingError::InaccessibleAccount(_) => json!("inaccessible"),
        BankingError::WrongPeriod(_) => json!("wrong_period"),
        BankingError::Request { response, operation } => json!(["request", response.status().as_u16(), operation]),
        BankingError::Http(error) => json!(["http", error.response().map(|response| response.status().as_u16())]),
        BankingError::Configuration(_) => json!("configuration"),
        BankingError::Malformed(_) => json!("malformed"),
        BankingError::Raised { status, .. } => json!(["raised", status]),
        BankingError::MissingPermission(_) => json!("missing_permission"),
        BankingError::Domain(_) => json!("domain"),
    }
}

#[laravel::test]
async fn account_failures_are_classified_as_the_sync_expects(_app: Application) -> laravel::Result<()> {
    let detail = |name: &str| json!({ "detail": { "error_name": name } });
    let cases: Vec<(&str, http::FakeResponse, Value)> = vec![
        (
            "aspsp error",
            status(
                400,
                json!({ "error": "ASPSP_ERROR", "message": "Error interacting with ASPSP" }),
            ),
            json!(["transient", 400, "ASPSP_ERROR", "OP"]),
        ),
        (
            "upstream 500",
            status(500, json!({ "code": 500 })),
            json!(["transient", 500, null, "OP"]),
        ),
        (
            "psu action required",
            status(403, detail("PsuActionRequiredException")),
            json!(["transient", 403, "PsuActionRequiredException", "OP"]),
        ),
        (
            "psu header not provided",
            status(
                422,
                json!({ "error": "PSU_HEADER_NOT_PROVIDED", "message": "PSU header not provided" }),
            ),
            json!(["transient", 422, null, "OP"]),
        ),
        (
            "expired session",
            status(401, json!({ "error": "EXPIRED_SESSION" })),
            json!("expired"),
        ),
        (
            "closed session",
            status(401, json!({ "error": "CLOSED_SESSION" })),
            json!("expired"),
        ),
        (
            "inaccessible",
            status(400, detail("AccountNotAccessibleException")),
            json!("inaccessible"),
        ),
        (
            "rate limit",
            status(429, json!({ "message": "Too many requests" })),
            json!(["request", 429, "OP"]),
        ),
        (
            "other 403",
            status(403, detail("SomethingElse")),
            json!(["our credentials", 403, "OP"]),
        ),
        (
            "unknown 401",
            status(401, json!({ "error": "NOPE" })),
            json!(["our credentials", 401, "OP"]),
        ),
        (
            "scalar detail",
            status(403, json!({ "detail": "PsuActionRequiredException" })),
            json!(["our credentials", 403, "OP"]),
        ),
        (
            "a 400 that isn't the bank's",
            status(
                400,
                json!({ "code": 400, "message": "Invalid request", "error": "VALIDATION_ERROR" }),
            ),
            json!(["request", 400, "OP"]),
        ),
        (
            "not json",
            http::response().status(400).body("<html>"),
            json!(["request", 400, "OP"]),
        ),
    ];

    for operation in ["transactions", "balances"] {
        for (name, response, expected) in &cases {
            let _http = http::fake().with("api.enablebanking.com/accounts/ext-123/*", response.clone());
            let result = if operation == "transactions" {
                provider()
                    .transactions("ext-123", "2026-12-01", "2026-12-18", None, None)
                    .await
                    .map(|_| ())
            } else {
                provider().balances("ext-123").await.map(|_| ())
            };
            let expected = serde_json::to_string(expected)?.replace("OP", operation);
            assert_eq!(
                kind(&result.expect_err(name)).to_string(),
                expected,
                "{operation}: {name}"
            );
        }

        let _http = http::fake().with("api.enablebanking.com/*", http::failed_connection());
        let result = if operation == "transactions" {
            provider()
                .transactions("ext-123", "2026-12-01", "2026-12-18", None, None)
                .await
                .map(|_| ())
        } else {
            provider().balances("ext-123").await.map(|_| ())
        };
        assert_eq!(kind(&result.unwrap_err()), json!(["transient", null, null, operation]));
    }

    Ok(())
}

#[laravel::test]
async fn the_transactions_window_refusals_read_as_a_period_problem(_app: Application) -> laravel::Result<()> {
    let aspsp = status(400, json!({ "error": "ASPSP_ERROR", "detail": "Unknown error" }));

    let _http = http::fake().with(
        "api.enablebanking.com/*",
        status(422, json!({ "message": "Wrong transactions period requested" })),
    );
    let error = provider()
        .transactions("a", "2026-12-01", "2026-12-18", None, None)
        .await
        .unwrap_err();
    assert_eq!(kind(&error), json!("wrong_period"));

    let _http = http::fake().with(
        "api.enablebanking.com/*",
        status(422, json!({ "message": "Invalid date" })),
    );
    let error = provider()
        .transactions("a", "2026-12-01", "2026-12-18", None, None)
        .await
        .unwrap_err();
    assert_eq!(kind(&error), json!(["request", 422, "transactions"]));

    // An opaque connector failure on a year-wide window is the window; on 90 days it's the bank.
    let _http = http::fake().with("api.enablebanking.com/*", aspsp.clone());
    let wide = provider()
        .transactions("a", "2025-12-18", "2026-12-18", None, None)
        .await
        .unwrap_err();
    assert_eq!(kind(&wide), json!("wrong_period"));
    let narrow = provider()
        .transactions("a", "2026-09-19", "2026-12-18", None, None)
        .await
        .unwrap_err();
    assert_eq!(kind(&narrow), json!(["transient", 400, "ASPSP_ERROR", "transactions"]));

    Ok(())
}

#[laravel::test]
async fn a_transactions_page_sends_the_window_and_reads_the_continuation(_app: Application) -> laravel::Result<()> {
    let http = http::fake().with(
        "api.enablebanking.com/accounts/a%2Fb/transactions*",
        json!({ "transactions": [{ "entry_reference": "1" }], "continuation_key": "next" }),
    );

    let page = provider()
        .transactions("a/b", "2026-12-01", "2026-12-18", Some("key"), Some("longest"))
        .await
        .expect("a page");

    assert_eq!(page.transactions.as_array().map(Vec::len), Some(1));
    assert_eq!(page.continuation_key.as_str(), Some("next"));
    http.assert_sent(|request| {
        request.url()
            == "https://api.enablebanking.com/accounts/a%2Fb/transactions?date_from=2026-12-01&date_to=2026-12-18&continuation_key=key&strategy=longest"
            && request.has_header("accept", "application/json")
    });

    Ok(())
}

#[laravel::test]
async fn a_missing_key_fails_without_reaching_the_provider(_app: Application) -> laravel::Result<()> {
    let http = http::fake();

    let error = EnableBankingProvider::new("id", "/nonexistent/key.pem")
        .institutions("ES")
        .await
        .unwrap_err();

    assert_eq!(kind(&error), json!("configuration"));
    http.assert_nothing_sent();

    Ok(())
}

#[laravel::test]
async fn the_bank_list_reads_a_body_as_php_does(_app: Application) -> laravel::Result<()> {
    let _http = http::fake().with(
        "api.enablebanking.com/*",
        http::response().body("<html>maintenance</html>"),
    );
    assert!(provider().institutions("ES").await.expect("no banks").is_empty());

    let _http = http::fake().with("api.enablebanking.com/*", json!({ "aspsps": [{ "country": "ES" }] }));
    let error = provider().institutions("ES").await.unwrap_err();
    assert_eq!(kind(&error), json!("malformed"));

    Ok(())
}

#[laravel::test]
async fn only_our_refused_credentials_are_told_apart_on_the_session_and_account_details(
    _app: Application,
) -> laravel::Result<()> {
    for (error, expected) in [("UNAUTHORIZED", "our credentials"), ("EXPIRED_SESSION", "http")] {
        let _http = http::fake().with("api.enablebanking.com/*", status(401, json!({ "error": error })));

        for failure in [
            provider().session("session-123").await.unwrap_err(),
            provider().account("ext-123").await.unwrap_err(),
        ] {
            assert_eq!(kind(&failure)[0], expected, "{error}: {failure:?}");
        }
    }

    Ok(())
}

#[laravel::test]
async fn our_credentials_being_rejected_is_logged_as_an_error_with_the_endpoint_it_came_from(
    _app: Application,
) -> laravel::Result<()> {
    let _http = http::fake().with(
        "api.enablebanking.com/*",
        status(401, json!({ "error": "UNAUTHORIZED" })),
    );
    let logs = Logs::capture();

    assert!(provider().session("session-secret").await.is_err());

    let logged = logs.reported();
    assert_eq!(logged.len(), 1, "{logged:?}");
    assert_eq!(logged[0].field("message"), Some("EnableBanking API error"));
    assert_eq!(logged[0].field("path"), Some("/sessions/{id}"));

    Ok(())
}

#[laravel::test]
async fn a_metered_quota_is_logged_as_a_warning_and_an_unexpected_status_as_an_error(
    _app: Application,
) -> laravel::Result<()> {
    for (code, level) in [(429, Level::WARN), (404, Level::ERROR)] {
        let _http = http::fake().with(
            "api.enablebanking.com/accounts/ext-123/balances",
            status(code, json!({ "code": code, "message": "Nope" })),
        );
        let logs = Logs::capture();

        assert!(provider().balances("ext-123").await.is_err());

        for other in [Level::WARN, Level::ERROR] {
            let logged = logs.at(other);
            assert_eq!(logged.len(), usize::from(other == level), "{code}: {logged:?}");
            assert!(
                logged
                    .iter()
                    .all(|line| line.field("message") == Some("EnableBanking API error"))
            );
        }
    }

    Ok(())
}

#[laravel::test]
async fn an_https_authorization_url_is_left_untouched(_app: Application) -> laravel::Result<()> {
    // The http:// URL in its query must survive: only the scheme is ever rewritten.
    let url = "https://tilisy.enablebanking.com/ais/start?redirect=http://localhost/callback";
    let _http = http::fake().with(
        "api.enablebanking.com/auth",
        json!({ "url": url, "authorization_id": "auth-2" }),
    );

    let authorization = provider()
        .start_authorization("CaixaBank", "ES", "https://example.com/callback", "state-2")
        .await?;

    assert_eq!(authorization.url, url);

    Ok(())
}

#[laravel::test]
async fn the_api_error_log_keeps_the_endpoint_shape_but_not_the_bank_identifiers(
    _app: Application,
) -> laravel::Result<()> {
    let _http = http::fake().with(
        "api.enablebanking.com/accounts/ext-secret-123/balances",
        status(429, json!({ "code": 429, "message": "Too many requests" })),
    );
    let logs = Logs::capture();

    assert!(provider().balances("ext-secret-123").await.is_err());

    let logged = logs.at(Level::WARN);
    assert_eq!(logged.len(), 1, "{logged:?}");
    assert_eq!(logged[0].field("path"), Some("/accounts/{id}/balances"));
    for level in [Level::ERROR, Level::WARN, Level::INFO] {
        let logged = logs.at(level);
        assert!(!format!("{logged:?}").contains("ext-secret-123"), "{logged:?}");
    }

    Ok(())
}
