//! Connecting a bank through Enable Banking (`AuthorizationControllerTest.php`,
//! `InstitutionControllerTest.php`): starting, renewing and completing an authorization. The
//! provider is always faked: no test reaches Enable Banking.

use crate::support;
use crate::support::logs::Logs;
use app::enums::{BankingConnectionActionReason, BankingConnectionStatus, BankingProvider, BankingSyncTrigger};
use app::jobs::banking::SyncBankingConnectionJob;
use app::mail::banking::BankingConnectionActionRequiredEmail;
use app::models::{Account, BankingConnection, User};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use laravel::http::client as http;
use laravel::mail;
use laravel::model::{create, update};
use laravel::queue;
use laravel::testing::prelude::*;
use laravel::time::{Timestamp, ToSpan};
use serde_json::{Value, json};
use tracing::Level;

fn app_with_enable_banking() -> Application {
    support::with_enable_banking(app::testing::configure()).create()
}

fn app_with_subscriptions() -> Application {
    support::with_enable_banking(app::testing::configure())
        .with_env("SUBSCRIPTIONS_ENABLED", "true")
        .create()
}

fn authorized() -> Value {
    json!({ "url": "http://bank.example.com/authorize", "authorization_id": "auth-123" })
}

fn session(accounts: Value) -> Value {
    json!({
        "session_id": "session-new",
        "aspsp": { "name": "Test Bank", "country": "ES" },
        "access": { "valid_until": "2027-03-18T10:00:00.000000+02:00" },
        "accounts": accounts,
    })
}

async fn fresh(connection: &BankingConnection) -> laravel::Result<BankingConnection> {
    Ok(BankingConnection::query()
        .filter(BankingConnection::id.eq(connection.id))
        .first()
        .await?
        .expect("the connection"))
}

async fn pending_with_state(user: &User, state: &str) -> laravel::Result<BankingConnection> {
    let connection = BankingConnection::factory().pending().create().await?;
    let mut connection = fresh(&connection).await?;
    update!(connection {
        user_id: user.id,
        aspsp_name: "Test Bank",
        aspsp_country: "ES",
        state_token: Some(state.to_owned()),
    })
    .await?;

    Ok(connection)
}

async fn linked_account(
    user: &User,
    connection: &BankingConnection,
    uid: &str,
    iban: Option<&str>,
) -> laravel::Result<Account> {
    create!(Account::factory() {
        user_id: user.id,
        banking_connection_id: Some(connection.id),
        external_account_id: Some(uid.to_owned()),
        iban: iban.map(ToOwned::to_owned),
    })
    .await
}

async fn external(account: &Account) -> laravel::Result<Option<String>> {
    Ok(Account::find(account.id)
        .await?
        .expect("the account")
        .external_account_id)
}

fn claims(token: &str) -> Value {
    let payload = token.split('.').nth(1).expect("a JWT");
    serde_json::from_slice(&URL_SAFE_NO_PAD.decode(payload).expect("base64url")).expect("JSON claims")
}

#[laravel::test(app = app_with_enable_banking)]
async fn users_can_start_bank_authorization(app: Application) -> laravel::Result<()> {
    let http = http::fake().with("api.enablebanking.com/auth", authorized());
    let user = User::factory().onboarded().create().await?;

    let response = app
        .post("/open-banking/authorize")
        .json(json!({ "aspsp_name": " Test Bank ", "country": "ES", "logo": "https://cdn.example.com/x.png" }))
        .acting_as(&user)
        .await;

    response.assert_ok();
    // The provider's http:// URL is upgraded: port 80 on its host never answers.
    assert_eq!(response.json()["redirect_url"], "https://bank.example.com/authorize");
    let connection = BankingConnection::query()
        .filter(BankingConnection::user_id.eq(user.id))
        .first()
        .await?
        .expect("a pending connection");
    assert_eq!(connection.status, BankingConnectionStatus::Pending);
    assert_eq!(connection.aspsp_name, "Test Bank");
    assert_eq!(connection.authorization_id.as_deref(), Some("auth-123"));
    let state = connection.state_token.clone().expect("a state token");
    assert_eq!(state.len(), 40);

    http.assert_sent(|request| {
        let body = request.data();
        let token = request
            .header("authorization")
            .unwrap_or_default()
            .trim_start_matches("Bearer ");
        let header: Value = serde_json::from_slice(
            &URL_SAFE_NO_PAD
                .decode(token.split('.').next().unwrap_or_default())
                .unwrap(),
        )
        .unwrap();
        let claims = claims(token);
        body["state"] == state.as_str()
            && body["aspsp"] == json!({ "name": "Test Bank", "country": "ES" })
            && body["redirect_url"] == "https://example.com/callback"
            && body["psu_type"] == "personal"
            && header == json!({ "typ": "JWT", "alg": "RS256", "kid": "test-app-id" })
            && claims["iss"] == "enablebanking.com"
            && claims["aud"] == "api.enablebanking.com"
            && claims["exp"].as_i64() == claims["iat"].as_i64().map(|iat| iat + 3600)
    });

    Ok(())
}

#[laravel::test(app = app_with_subscriptions)]
async fn free_tier_users_cannot_start_bank_authorization(app: Application) -> laravel::Result<()> {
    let http = http::fake();
    let user = User::factory().onboarded().create().await?;

    app.post("/open-banking/authorize")
        .json(json!({ "aspsp_name": "Test Bank", "country": "ES" }))
        .acting_as(&user)
        .await
        .assert_status(402)
        .assert_json(json!({ "redirect": "http://localhost/subscribe" }));

    http.assert_nothing_sent();
    assert!(!user.banking_connections().exists().await?);

    Ok(())
}

#[laravel::test(app = app_with_enable_banking)]
async fn a_provider_outage_answers_authorization_with_a_503(app: Application) -> laravel::Result<()> {
    let _http = http::fake().with("api.enablebanking.com/*", 502);
    let user = User::factory().onboarded().create().await?;

    app.post("/open-banking/authorize")
        .json(json!({ "aspsp_name": "Test Bank", "country": "ES" }))
        .acting_as(&user)
        .await
        .assert_status(503)
        .assert_json(json!({
            "message": "The bank connection service isn't responding right now. Please try again in a moment."
        }));
    assert!(!user.banking_connections().exists().await?);

    Ok(())
}

#[laravel::test(app = app_with_enable_banking)]
async fn a_client_error_on_the_connect_flow_is_a_server_error(app: Application) -> laravel::Result<()> {
    let _http = http::fake().with("api.enablebanking.com/*", 400);
    let user = User::factory().onboarded().create().await?;

    app.post("/open-banking/authorize")
        .json(json!({ "aspsp_name": "Test Bank", "country": "ES" }))
        .acting_as(&user)
        .await
        .assert_server_error();

    Ok(())
}

#[laravel::test(app = app_with_enable_banking)]
async fn institutions_mark_only_the_curated_banks_as_beta(app: Application) -> laravel::Result<()> {
    let http = http::fake().with(
        "api.enablebanking.com/aspsps*",
        json!({ "aspsps": [
            { "name": "DKB", "country": "DE", "logo": "https://x/dkb.png", "beta": false, "required_psu_headers": ["Psu-Ip-Address"] },
            { "name": "Sparkasse", "country": "DE", "beta": true, "maximum_consent_validity": 7_776_000 },
        ]}),
    );
    let user = User::factory().onboarded().create().await?;

    app.get("/open-banking/institutions?country=DE")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_exact_json(json!([
            { "name": "DKB", "country": "DE", "logo": "https://x/dkb.png", "maximum_consent_validity": null, "required_psu_headers": ["Psu-Ip-Address"], "beta": true },
            { "name": "Sparkasse", "country": "DE", "logo": null, "maximum_consent_validity": 7_776_000, "required_psu_headers": [], "beta": false },
        ]));
    http.assert_sent(|request| request.url() == "https://api.enablebanking.com/aspsps?country=DE&psu_type=personal");

    app.get("/open-banking/institutions?country=DEU")
        .acting_as(&user)
        .header("accept", "application/json")
        .await
        .assert_status(422)
        .assert_json_path("errors.country", json!(["The country field must be 2 characters."]));

    Ok(())
}

#[laravel::test(app = app_with_enable_banking)]
async fn callback_with_a_valid_code_parks_the_accounts_for_mapping(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let _http = http::fake().with(
        "api.enablebanking.com/sessions",
        session(json!([
            { "uid": "uid-1", "currency": "EUR", "name": "MAIN", "account_id": { "iban": "ES111" } },
        ])),
    );
    let user = User::factory().onboarded().create().await?;
    let connection = pending_with_state(&user, "state-1").await?;

    app.get("/open-banking/callback?code=code-1&state=state-1")
        .acting_as(&user)
        .await
        .assert_redirect_to(format!(
            "http://localhost/open-banking/connections/{}/map-accounts",
            connection.id
        ));

    let connection = fresh(&connection).await?;
    assert_eq!(connection.status, BankingConnectionStatus::AwaitingMapping);
    assert_eq!(connection.session_id.as_deref(), Some("session-new"));
    assert!(connection.state_token.is_none());
    // The written wall-clock time, as Eloquent stores Carbon's parse of it.
    assert_eq!(
        connection.valid_until,
        Some("2027-03-18T10:00:00Z".parse::<Timestamp>()?)
    );
    assert_eq!(
        connection.pending_accounts_data.unwrap()[0]["account_id"]["iban"],
        "ES111"
    );
    queue.assert_nothing_pushed();

    Ok(())
}

#[laravel::test(app = app_with_enable_banking)]
async fn callback_during_onboarding_creates_a_single_account_right_away(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let _http = http::fake().with(
        "api.enablebanking.com/sessions",
        session(json!([{ "uid": "uid-1", "currency": "usd", "product": "CUENTA NOMINA", "account_id": { "iban": "ES111" } }])),
    );
    let user = User::factory().not_onboarded().create().await?;
    let connection = pending_with_state(&user, "state-1").await?;

    app.get("/open-banking/callback?code=c&state=state-1")
        .acting_as(&user)
        .await
        .assert_redirect_to("http://localhost/onboarding?step=create-account")
        .assert_session_has("success", "Bank account connected successfully.");

    let account = Account::query()
        .filter(Account::banking_connection_id.eq(Some(connection.id)))
        .first()
        .await?
        .expect("the account");
    assert_eq!(account.name, "Cuenta Nomina");
    assert_eq!(account.currency_code, "USD");
    assert_eq!(account.external_account_id.as_deref(), Some("uid-1"));
    let connection = fresh(&connection).await?;
    assert_eq!(connection.status, BankingConnectionStatus::Active);
    assert!(connection.pending_accounts_data.is_none());
    queue.assert_pushed_where::<SyncBankingConnectionJob>(|job| {
        job.banking_connection.id == connection.id && job.trigger == BankingSyncTrigger::Connect
    });

    Ok(())
}

#[laravel::test(app = app_with_enable_banking)]
async fn callback_during_onboarding_leaves_a_multi_account_bank_to_choose_from(
    app: Application,
) -> laravel::Result<()> {
    let queue = queue::fake();
    let _http = http::fake().with(
        "api.enablebanking.com/sessions",
        session(json!([{ "uid": "a" }, { "uid": "b" }, { "name": "no uid" }])),
    );
    let user = User::factory().not_onboarded().create().await?;
    let connection = pending_with_state(&user, "state-1").await?;

    app.get("/open-banking/callback?code=c&state=state-1")
        .acting_as(&user)
        .await
        .assert_redirect_to("http://localhost/onboarding?step=create-account");

    assert_eq!(
        fresh(&connection).await?.status,
        BankingConnectionStatus::AwaitingMapping
    );
    assert!(!connection.accounts().exists().await?);
    queue.assert_nothing_pushed();

    Ok(())
}

#[laravel::test(app = app_with_enable_banking)]
async fn callback_without_a_session_renders_the_completion_page(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let _http = http::fake().with("api.enablebanking.com/sessions", session(json!([{ "uid": "a" }])));
    let user = User::factory().onboarded().create().await?;
    let connection = pending_with_state(&user, "state-1").await?;

    app.get("/open-banking/callback?code=c&state=state-1")
        .header("x-inertia", "true")
        .await
        .assert_ok()
        .assert_json_path("component", "open-banking/connection-complete")
        .assert_json_path("props.status", "success")
        .assert_json_path("props.message", "Your bank account is connected.")
        .assert_json_path("props.bank", "Test Bank");
    assert_eq!(
        fresh(&connection).await?.status,
        BankingConnectionStatus::AwaitingMapping
    );

    Ok(())
}

#[laravel::test(app = app_with_enable_banking)]
async fn callback_without_a_session_or_a_state_redirects_to_login(app: Application) {
    app.get("/open-banking/callback?code=c")
        .await
        .assert_redirect_to("http://localhost/login")
        .assert_session_has("error", "Please log back in to finish connecting your bank account.");
}

#[laravel::test(app = app_with_enable_banking)]
async fn callback_errors_drop_a_new_connection_and_keep_a_reconnect(app: Application) -> laravel::Result<()> {
    let user = User::factory().not_onboarded().create().await?;
    let new_connection = pending_with_state(&user, "new").await?;

    app.get("/open-banking/callback?error=access_denied&error_description=Cancelled%20by%20user&state=new")
        .acting_as(&user)
        .await
        .assert_redirect_to(
            "http://localhost/onboarding?step=create-account&connect_error=Test%20Bank&connect_country=ES",
        )
        .assert_session_has("error", "Cancelled by user");
    assert!(fresh(&new_connection).await?.deleted_at.is_some());

    let user = User::factory().onboarded().create().await?;
    let reconnect = pending_with_state(&user, "old").await?;
    linked_account(&user, &reconnect, "uid-1", None).await?;
    app.get("/open-banking/callback?error=server_error&error_description=boom&state=old")
        .acting_as(&user)
        .await
        .assert_redirect_to("http://localhost/settings/connections")
        .assert_session_has(
            "error",
            "We could not complete the connection with your bank. Please try again later.",
        );
    let reconnect = fresh(&reconnect).await?;
    assert_eq!(reconnect.status, BankingConnectionStatus::Error);
    assert!(reconnect.deleted_at.is_none());
    // The state token survives, so the winner of the PWA race can still claim the attempt.
    assert_eq!(reconnect.state_token.as_deref(), Some("old"));

    Ok(())
}

/// A reconnect of a connection that `reason` broke two days ago, left at the bank: `state-1`.
async fn reconnecting(user: &User, reason: BankingConnectionActionReason) -> laravel::Result<BankingConnection> {
    let mut connection = create!(BankingConnection::factory().requiring_user_action(reason) {
        user_id: user.id,
        aspsp_name: "Test Bank",
        aspsp_country: "ES",
        state_token: Some("state-1".to_owned()),
    })
    .await?;
    // The hooks stamp it on the way in: the bank ended the consent before its `valid_until`.
    update!(connection {
        broken_at: Some(laravel::now().timestamp() - 48.hours()),
        consecutive_sync_failures: if reason == BankingConnectionActionReason::ConsentExpired {
            0
        } else {
            connection.consecutive_sync_failures
        },
    })
    .await?;
    update!(connection {
        status: BankingConnectionStatus::Pending
    })
    .await?;
    linked_account(user, &connection, "uid-1", None).await?;

    fresh(&connection).await
}

#[laravel::test(app = app_with_enable_banking)]
async fn cancelling_a_reconnect_keeps_why_the_connection_needs_its_owner(app: Application) -> laravel::Result<()> {
    let mails = mail::fake();

    for reason in [
        BankingConnectionActionReason::ConsentExpired,
        BankingConnectionActionReason::SyncKeepsFailing,
        BankingConnectionActionReason::BankKeepsRejecting,
    ] {
        BankingConnection::query().update().state_token(None::<String>).await?;
        let user = User::factory().onboarded().create().await?;
        let before = reconnecting(&user, reason).await?;

        app.get("/open-banking/callback?error=access_denied&error_description=Cancelled%20by%20user&state=state-1")
            .acting_as(&user)
            .await
            .assert_redirect_to("http://localhost/settings/connections")
            .assert_session_has("error", "Cancelled by user");

        let after = fresh(&before).await?;
        assert_eq!(after.status, reason.status(), "{reason:?}");
        assert_eq!(after.required_action_reason(), Some(reason), "{reason:?}");
        assert_eq!(after.consecutive_sync_failures, before.consecutive_sync_failures);
        assert_eq!(after.broken_at, before.broken_at, "{reason:?}");
        assert_eq!(after.error_message.as_deref(), Some("Cancelled by user"));
        assert!(
            BankingConnection::query()
                .filter(BankingConnection::id.eq(after.id) & BankingConnection::requiring_user_action())
                .exists()
                .await?,
            "{reason:?}"
        );
        let page = app.get("/settings/connections").acting_as(&user).await.assert_inertia();
        assert_eq!(
            page.prop("connections")
                .map(|connections| &connections[0]["requires_action"]),
            Some(&json!(true)),
            "{reason:?}"
        );
    }
    assert!(mails.queued::<BankingConnectionActionRequiredEmail>().is_empty());

    Ok(())
}

#[laravel::test(app = app_with_enable_banking)]
async fn a_late_cancellation_leaves_a_reconnect_that_went_through(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let _http = http::fake().with("api.enablebanking.com/sessions", session(json!([{ "uid": "uid-2" }])));
    let user = User::factory().onboarded().create().await?;
    let mut loaded_by_the_cancellation = reconnecting(&user, BankingConnectionActionReason::ConsentExpired).await?;
    app.get("/open-banking/callback?code=c&state=state-1")
        .acting_as(&user)
        .await
        .assert_session_has("success", "Bank account reconnected successfully.");

    loaded_by_the_cancellation
        .abandon_authorization("Cancelled by user".to_owned())
        .await?;

    let connection = fresh(&loaded_by_the_cancellation).await?;
    assert_eq!(connection.status, BankingConnectionStatus::Active);
    assert_eq!(connection.error_message, None);

    Ok(())
}

#[laravel::test(app = app_with_enable_banking)]
async fn a_late_cancellation_leaves_the_accounts_of_a_new_connection_waiting(app: Application) -> laravel::Result<()> {
    let _http = http::fake().with("api.enablebanking.com/sessions", session(json!([{ "uid": "a" }])));
    let user = User::factory().onboarded().create().await?;
    let mut loaded_by_the_cancellation = pending_with_state(&user, "state-1").await?;
    app.get("/open-banking/callback?code=c&state=state-1")
        .acting_as(&user)
        .await
        .assert_redirect();

    loaded_by_the_cancellation
        .abandon_authorization("Cancelled by user".to_owned())
        .await?;

    let connection = fresh(&loaded_by_the_cancellation).await?;
    assert_eq!(connection.status, BankingConnectionStatus::AwaitingMapping);
    assert!(connection.deleted_at.is_none());

    Ok(())
}

#[laravel::test(app = app_with_enable_banking)]
async fn cancelling_an_early_renewal_leaves_the_connection_syncing(app: Application) -> laravel::Result<()> {
    let user = User::factory().onboarded().create().await?;
    let mut connection = pending_with_state(&user, "state-1").await?;
    update!(connection {
        status: BankingConnectionStatus::Active
    })
    .await?;
    linked_account(&user, &connection, "uid-1", None).await?;

    app.get("/open-banking/callback?error=access_denied&state=state-1")
        .acting_as(&user)
        .await
        .assert_session_has("error", "Authorization was denied or cancelled.");

    let connection = fresh(&connection).await?;
    assert_eq!(connection.status, BankingConnectionStatus::Active);
    assert_eq!(connection.error_message, None);

    Ok(())
}

#[laravel::test(app = app_with_enable_banking)]
async fn callback_clears_the_state_token_when_the_session_exchange_fails(app: Application) -> laravel::Result<()> {
    let _http = http::fake().with("api.enablebanking.com/sessions", 400);
    let user = User::factory().onboarded().create().await?;
    let connection = pending_with_state(&user, "state-1").await?;

    app.get("/open-banking/callback?code=bad&state=state-1")
        .acting_as(&user)
        .await
        .assert_redirect_to("http://localhost/settings/connections")
        .assert_session_has("error", "Failed to connect to your bank. Please try again.");
    assert!(fresh(&connection).await?.state_token.is_none());

    app.get("/open-banking/callback?code[]=x&state=state-1")
        .acting_as(&user)
        .await
        .assert_session_has("error", "No authorization code received.");

    Ok(())
}

#[laravel::test(app = app_with_enable_banking)]
async fn a_valid_code_restores_the_connection_a_cancelled_callback_deleted(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let _http = http::fake().with("api.enablebanking.com/sessions", session(json!([{ "uid": "a" }])));
    let user = User::factory().onboarded().create().await?;
    let mut connection = pending_with_state(&user, "state-1").await?;
    update!(connection {
        deleted_at: Some(laravel::now().timestamp())
    })
    .await?;

    app.get("/open-banking/callback?code=c&state=state-1")
        .acting_as(&user)
        .await
        .assert_redirect();

    let connection = fresh(&connection).await?;
    assert!(connection.deleted_at.is_none());
    assert_eq!(connection.status, BankingConnectionStatus::AwaitingMapping);

    Ok(())
}

#[laravel::test(app = app_with_enable_banking)]
async fn a_reconnect_points_accounts_at_the_new_uids_by_iban_then_position(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let _http = http::fake().with(
        "api.enablebanking.com/sessions",
        session(json!([
            { "uid": "new-positional", "account_id": { "iban": "ES999" } },
            { "uid": "new-by-iban", "account_id": { "iban": "ES222" } },
        ])),
    );
    let user = User::factory().onboarded().create().await?;
    let mut connection = pending_with_state(&user, "state-1").await?;
    update!(connection {
        status: BankingConnectionStatus::Error,
        consecutive_sync_failures: 3,
        action_required_reason: Some(BankingConnectionActionReason::BankKeepsRejecting),
        error_message: Some("broken".to_owned()),
    })
    .await?;
    let legacy = linked_account(&user, &connection, "old-1", None).await?;
    let by_iban = linked_account(&user, &connection, "old-2", Some("ES222")).await?;
    let gone = linked_account(&user, &connection, "old-3", Some("ES333")).await?;

    app.get("/open-banking/callback?code=c&state=state-1")
        .acting_as(&user)
        .await
        .assert_redirect_to("http://localhost/settings/connections")
        .assert_session_has("success", "Bank account reconnected successfully.");

    assert_eq!(external(&by_iban).await?.as_deref(), Some("new-by-iban"));
    // Ordered by creation: the legacy account takes the first uid left, the closed one nothing.
    let (legacy_uid, gone_uid) = (external(&legacy).await?, external(&gone).await?);
    assert_eq!(legacy_uid.as_deref(), Some("new-positional"));
    assert_eq!(gone_uid, None);
    let connection = fresh(&connection).await?;
    assert_eq!(connection.status, BankingConnectionStatus::Active);
    assert_eq!(connection.consecutive_sync_failures, 0);
    assert!(connection.error_message.is_none() && connection.state_token.is_none());
    assert_eq!(connection.action_required_reason, None);
    queue.assert_pushed_where::<SyncBankingConnectionJob>(|job| job.trigger == BankingSyncTrigger::Reconnect);

    Ok(())
}

#[laravel::test(app = app_with_enable_banking)]
async fn a_reconnect_repoints_a_same_bank_sibling_the_session_covers(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let _http = http::fake().with(
        "api.enablebanking.com/sessions",
        session(json!([
            { "uid": "mine", "account_id": { "iban": "ES111" } },
            { "uid": "sibling", "account_id": { "iban": "ES222" } },
            { "uid": "twin-a", "account_id": { "iban": "ES333" } },
            { "uid": "twin-b", "account_id": { "iban": "ES333" } },
        ])),
    );
    let user = User::factory().onboarded().create().await?;
    let connection = pending_with_state(&user, "state-1").await?;
    linked_account(&user, &connection, "old", Some("ES111")).await?;
    let sibling = pending_with_state(&user, "other").await?;
    let mut sibling = fresh(&sibling).await?;
    update!(sibling {
        status: BankingConnectionStatus::Expired,
        state_token: None::<String>
    })
    .await?;
    let covered = linked_account(&user, &sibling, "sibling-old", Some("ES222")).await?;
    // A sibling holding the twice-listed IBAN is no evidence, so it's left alone.
    let twin = pending_with_state(&user, "twin").await?;
    linked_account(&user, &twin, "twin-old", Some("ES333")).await?;

    app.get("/open-banking/callback?code=c&state=state-1")
        .acting_as(&user)
        .await
        .assert_redirect();

    assert_eq!(
        Account::find(covered.id).await?.unwrap().external_account_id.as_deref(),
        Some("sibling")
    );
    let sibling = fresh(&sibling).await?;
    assert_eq!(sibling.status, BankingConnectionStatus::Active);
    assert_eq!(sibling.session_id.as_deref(), Some("session-new"));
    assert_eq!(fresh(&twin).await?.status, BankingConnectionStatus::Pending);
    queue.assert_pushed_times::<SyncBankingConnectionJob>(2);

    Ok(())
}

#[laravel::test(app = app_with_enable_banking)]
async fn reauthorize_renews_who_it_may_and_refuses_the_rest(app: Application) -> laravel::Result<()> {
    let _http = http::fake().with("api.enablebanking.com/auth", authorized());
    let user = User::factory().onboarded().create().await?;

    let active = BankingConnection::factory().create().await?;
    let mut active = fresh(&active).await?;
    update!(active { user_id: user.id }).await?;
    app.post(format!("/open-banking/connections/{}/reauthorize", active.id))
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_json(json!({ "redirect_url": "https://bank.example.com/authorize", "connection_id": active.id }));
    // A healthy connection keeps syncing while the user is at the bank.
    assert_eq!(fresh(&active).await?.status, BankingConnectionStatus::Active);

    let mut errored = fresh(&BankingConnection::factory().error().create().await?).await?;
    update!(errored { user_id: user.id }).await?;
    app.post(format!("/open-banking/connections/{}/reauthorize", errored.id))
        .acting_as(&user)
        .await
        .assert_ok();
    let errored = fresh(&errored).await?;
    assert_eq!(errored.status, BankingConnectionStatus::Pending);
    assert!(errored.error_message.is_none());

    let mut revoked = fresh(&BankingConnection::factory().revoked().create().await?).await?;
    update!(revoked {
        user_id: user.id,
        valid_until: None::<Timestamp>
    })
    .await?;
    app.post(format!("/open-banking/connections/{}/reauthorize", revoked.id))
        .acting_as(&user)
        .await
        .assert_status(422)
        .assert_json(json!({ "error": "Only active, error, expired or unfinished reconnects can be re-authorized." }));

    let mut wise = fresh(
        &BankingConnection::factory()
            .api_key_provider(BankingProvider::Wise)
            .create()
            .await?,
    )
    .await?;
    update!(wise { user_id: user.id }).await?;
    app.post(format!("/open-banking/connections/{}/reauthorize", wise.id))
        .acting_as(&user)
        .await
        .assert_status(422)
        .assert_json(json!({ "error": "Only EnableBanking connections can be re-authorized." }));

    let someone_elses = BankingConnection::factory().create().await?;
    app.post(format!("/open-banking/connections/{}/reauthorize", someone_elses.id))
        .acting_as(&user)
        .await
        .assert_status(403);

    Ok(())
}

#[laravel::test(app = app_with_enable_banking)]
async fn the_reconnect_link_goes_to_the_bank_or_back_with_the_outage(app: Application) -> laravel::Result<()> {
    let user = User::factory().onboarded().create().await?;
    let mut expired = fresh(&BankingConnection::factory().expired().create().await?).await?;
    update!(expired { user_id: user.id }).await?;

    {
        let _http = http::fake().with("api.enablebanking.com/auth", authorized());
        app.get(format!("/open-banking/connections/{}/reconnect", expired.id))
            .acting_as(&user)
            .await
            .assert_redirect_to("https://bank.example.com/authorize");
        assert_eq!(fresh(&expired).await?.status, BankingConnectionStatus::Pending);
    }

    let _http = http::fake().with("api.enablebanking.com/auth", http::failed_connection());
    app.get(format!("/open-banking/connections/{}/reconnect", expired.id))
        .acting_as(&user)
        .await
        .assert_redirect_to("http://localhost/settings/connections")
        .assert_session_has(
            "error",
            "The bank connection service isn't responding right now. Please try again in a moment.",
        );

    Ok(())
}

#[laravel::test(app = app_with_enable_banking)]
async fn a_callback_is_refused_when_someone_else_is_signed_in(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let provider = http::fake().with("api.enablebanking.com/sessions", session(json!([{ "uid": "a" }])));
    let owner = User::factory().onboarded().create().await?;
    let connection = pending_with_state(&owner, "state-1").await?;
    let message = "This bank connection was started from a different account. Sign in with that account and connect the bank again.";

    let someone_else = User::factory().onboarded().create().await?;
    for query in ["code=c", "error=access_denied"] {
        app.get(format!("/open-banking/callback?{query}&state=state-1"))
            .acting_as(&someone_else)
            .await
            .assert_redirect_to("http://localhost/settings/connections")
            .assert_session_has("error", message);
    }
    // Still onboarding: the bank isn't theirs to retry, so it isn't named.
    let newcomer = User::factory().not_onboarded().create().await?;
    app.get("/open-banking/callback?code=c&state=state-1")
        .acting_as(&newcomer)
        .await
        .assert_redirect_to("http://localhost/onboarding?step=create-account")
        .assert_session_has("error", message);

    assert!(provider.sent().is_empty(), "the code isn't spent");
    let untouched = fresh(&connection).await?;
    assert_eq!(untouched.status, BankingConnectionStatus::Pending);
    assert_eq!(untouched.state_token.as_deref(), Some("state-1"));
    assert!(untouched.deleted_at.is_none());

    app.get("/open-banking/callback?code=c&state=state-1")
        .acting_as(&owner)
        .await
        .assert_redirect();
    assert_eq!(
        fresh(&connection).await?.status,
        BankingConnectionStatus::AwaitingMapping
    );

    Ok(())
}

#[laravel::test(app = app_with_enable_banking)]
async fn a_logo_on_the_host_the_client_claims_is_not_one_of_our_uploads(app: Application) -> laravel::Result<()> {
    let _http = http::fake().with("api.enablebanking.com/auth", authorized());
    let user = User::factory().onboarded().create().await?;

    for (logo, kept) in [
        ("http://evil.localhost:8443/storage/banks/logos/x.png", None),
        (
            "http://localhost/storage/banks/logos/x.png",
            Some("http://localhost/storage/banks/logos/x.png"),
        ),
    ] {
        let response = app
            .post("/open-banking/authorize")
            .acting_as(&user)
            .header("host", "evil.localhost:8443")
            .header("x-forwarded-host", "evil.localhost:8443")
            .json(json!({ "aspsp_name": "Test Bank", "country": "ES", "logo": logo }))
            .await;
        response.assert_ok();
        let body: Value = serde_json::from_str(&response.text())?;
        let id: laravel::str::Uuid = serde_json::from_value(body["connection_id"].clone())?;
        let connection = BankingConnection::query()
            .filter(BankingConnection::id.eq(id))
            .first()
            .await?
            .expect("the connection");
        assert_eq!(connection.aspsp_logo.as_deref(), kept);
    }

    Ok(())
}

#[laravel::test(app = app_with_enable_banking)]
async fn callback_logs_the_bank_behind_an_authorization_error(app: Application) -> laravel::Result<()> {
    let user = User::factory().onboarded().create().await?;
    let connection = pending_with_state(&user, "state-token-logged").await?;
    let logs = Logs::capture();

    app.get("/open-banking/callback?error=server_error&state=state-token-logged")
        .acting_as(&user)
        .await
        .assert_redirect();

    let warnings = logs.at(Level::WARN);
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert_eq!(warnings[0].field("message"), Some("EnableBanking authorization error"));
    assert_eq!(warnings[0].field("error"), Some("server_error"));
    assert_eq!(warnings[0].field("aspsp_name"), Some("Test Bank"));
    assert_eq!(
        warnings[0].field("connection_id"),
        Some(connection.id.to_string().as_str())
    );

    Ok(())
}

#[laravel::test(app = app_with_enable_banking)]
async fn callback_logs_what_it_got_when_it_cannot_attribute_the_callback(app: Application) {
    for (query, present) in [("?code=test-code&state=unknown-token", "true"), ("", "false")] {
        let logs = Logs::capture();

        app.get(format!("/open-banking/callback{query}"))
            .await
            .assert_redirect();

        let warnings = logs.at(Level::WARN);
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert_eq!(
            warnings[0].field("message"),
            Some("EnableBanking callback could not be attributed to a user")
        );
        assert_eq!(warnings[0].field("has_state"), Some(present));
        assert_eq!(warnings[0].field("has_code"), Some(present));
        // Presence only: the state token and the code are credentials.
        assert_eq!(warnings[0].fields.len(), 3, "{warnings:?}");
    }
}
