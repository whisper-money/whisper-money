//! The connections page and which of a connection's accounts sync (`ConnectionControllerTest.php`,
//! `AccountMappingTest.php`, `ConnectionAccountTest.php`). The provider is always faked: no test
//! reaches Enable Banking.

use crate::support;
use crate::support::logs::Logs;
use app::actions::open_banking::create_accounts_from_pending;
use app::enums::{AccountType, BankingConnectionStatus, BankingProvider, BankingSyncTrigger};
use app::http::handlers::open_banking::connections::next_scheduled_sync_at;
use app::jobs::banking::SyncBankingConnectionJob;
use app::models::concerns::SoftDeletes;
use app::models::{Account, AccountBalance, BankingConnection, Transaction, User};
use laravel::http::client as http;
use laravel::model::{create, update};
use laravel::queue;
use laravel::testing::prelude::*;
use laravel::time::{Timestamp, ToSpan};
use serde_json::{Value, json};
use tracing::Level;

fn app_with_enable_banking() -> Application {
    support::with_enable_banking(app::testing::configure()).create()
}

async fn fresh(connection: &BankingConnection) -> laravel::Result<BankingConnection> {
    Ok(BankingConnection::query()
        .filter(BankingConnection::id.eq(connection.id))
        .first()
        .await?
        .expect("the connection"))
}

async fn fresh_account(account: &Account) -> laravel::Result<Account> {
    Ok(Account::query()
        .filter(Account::id.eq(account.id))
        .first()
        .await?
        .expect("the account"))
}

/// A connection of the user's, built from the factory's `state`.
async fn connection_of(
    user: &User,
    factory: app::models::BankingConnectionFactory,
) -> laravel::Result<BankingConnection> {
    let mut connection = fresh(&factory.create().await?).await?;
    update!(connection { user_id: user.id }).await?;

    Ok(connection)
}

async fn synced_account(user: &User, connection: &BankingConnection, uid: &str) -> laravel::Result<Account> {
    create!(Account::factory() {
        user_id: user.id,
        banking_connection_id: Some(connection.id),
        external_account_id: Some(uid.to_owned()),
    })
    .await
}

/// The page offers its repair buttons from these three fields.
#[laravel::test(app = app_with_enable_banking)]
async fn the_connections_page_says_what_a_broken_connection_needs(app: Application) -> laravel::Result<()> {
    let past = "2020-01-01T00:00:00Z".parse::<Timestamp>()?;
    let bank = BankingProvider::EnableBanking;
    for (provider, status, valid_until, failures, expected) in [
        (
            bank,
            BankingConnectionStatus::Active,
            None,
            0,
            json!([false, null, null]),
        ),
        (
            bank,
            BankingConnectionStatus::Active,
            Some(past),
            0,
            json!([true, "consent_expired", "reconnect"]),
        ),
        (
            bank,
            BankingConnectionStatus::Expired,
            None,
            0,
            json!([true, "consent_expired", "reconnect"]),
        ),
        (
            bank,
            BankingConnectionStatus::Error,
            None,
            2,
            json!([false, null, null]),
        ),
        (
            bank,
            BankingConnectionStatus::Error,
            None,
            3,
            json!([true, "sync_failing", "reconnect"]),
        ),
        (
            BankingProvider::Wise,
            BankingConnectionStatus::Error,
            None,
            4,
            json!([true, "auth_failed", "update_credentials"]),
        ),
    ] {
        let user = User::factory().onboarded().create().await?;
        let mut connection = connection_of(&user, BankingConnection::factory()).await?;
        update!(connection {
            provider: provider,
            status: status,
            valid_until: valid_until,
            consecutive_sync_failures: failures,
        })
        .await?;

        let page = app.get("/settings/connections").acting_as(&user).await.assert_inertia();
        let shown = &page.prop("connections").cloned().unwrap_or_default()[0];

        assert_eq!(
            json!([
                shown["requires_action"],
                shown["action_reason"],
                shown["required_action"]
            ]),
            expected
        );
    }

    Ok(())
}

#[laravel::test(app = app_with_enable_banking)]
async fn the_connections_page_lists_the_users_connections_with_their_state(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-12-18T10:30:00Z".parse::<Timestamp>()?);
    let user = User::factory().onboarded().create().await?;
    let active = connection_of(&user, BankingConnection::factory()).await?;
    synced_account(&user, &active, "uid-1").await?;
    let backing_off = connection_of(&user, BankingConnection::factory().rate_limited()).await?;
    let mut backing_off = fresh(&backing_off).await?;
    update!(backing_off {
        rate_limited_until: Some("2099-01-01T00:00:00Z".parse::<Timestamp>()?),
        created_at: Some("2026-12-01T00:00:00Z".parse::<Timestamp>()?),
    })
    .await?;
    let mut beta = connection_of(&user, BankingConnection::factory().awaiting_mapping()).await?;
    update!(beta {
        aspsp_name: "Revolut",
        aspsp_country: "ES",
        created_at: Some("2026-11-01T00:00:00Z".parse::<Timestamp>()?),
    })
    .await?;
    BankingConnection::factory().create().await?;

    let page = app.get("/settings/connections").acting_as(&user).await.assert_inertia();
    let connections = page.prop("connections").cloned().unwrap_or_default();
    let state: Vec<Value> = connections
        .as_array()
        .expect("a list")
        .iter()
        .map(|connection| {
            json!([
                connection["id"],
                connection["accounts_count"],
                connection["has_pending_accounts"],
                connection["can_sync_manually"],
                connection["next_sync_attempt_at"],
            ])
        })
        .collect();

    // The scheduler reads the wall clock, as PHP's does, not the travelled one.
    let next_run = next_scheduled_sync_at(Timestamp::now())
        .strftime("%Y-%m-%dT%H:%M:%S%.6fZ")
        .to_string();
    assert_eq!(
        state,
        [
            json!([active.id, 1, false, true, next_run]),
            json!([backing_off.id, 0, false, false, "2099-01-01T00:00:00.000000Z"]),
            json!([beta.id, 0, true, true, next_run]),
        ]
    );
    assert_eq!(connections[2]["is_beta"], beta.is_beta());
    assert!(connections[0].get("session_id").is_none() && connections[0].get("pending_accounts_data").is_none());

    Ok(())
}

#[laravel::test(app = app_with_enable_banking)]
async fn a_manual_sync_restarts_what_may_be_retried(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let user = User::factory().onboarded().create().await?;
    let sync = async |connection: &BankingConnection| {
        app.post(format!("/settings/connections/{}/sync", connection.id))
            .acting_as(&user)
            .header("referer", "http://localhost/settings/connections")
            .await
    };

    let active = connection_of(&user, BankingConnection::factory()).await?;
    let response = sync(&active).await;
    response.assert_redirect_to("http://localhost/settings/connections");
    assert_eq!(
        response.session("success"),
        Some(&json!("Sync started. Transactions will be updated shortly."))
    );
    queue.assert_pushed_where::<SyncBankingConnectionJob>(|job| {
        job.banking_connection.id == active.id && job.trigger == BankingSyncTrigger::Manual
    });

    let expired = connection_of(&user, BankingConnection::factory().expired()).await?;
    assert_eq!(
        sync(&expired).await.session("error"),
        Some(&json!("Connection is not active."))
    );

    let backing_off = connection_of(&user, BankingConnection::factory().rate_limited()).await?;
    assert_eq!(
        sync(&backing_off).await.session("error"),
        Some(&json!(
            "Your bank limits how often we can fetch your data. We will retry automatically."
        ))
    );

    // The scheduler gave up on an errored connection: a manual retry is its way back, backoff or not.
    let mut stranded = connection_of(&user, BankingConnection::factory().error()).await?;
    update!(stranded {
        rate_limited_until: Some(laravel::now().timestamp() + 1.hour()),
    })
    .await?;
    sync(&stranded).await.assert_redirect();
    let stranded = fresh(&stranded).await?;
    assert_eq!(stranded.status, BankingConnectionStatus::Active);
    assert_eq!(stranded.consecutive_sync_failures, 0);
    assert!(stranded.rate_limited_until.is_none() && stranded.error_message.is_none());
    queue.assert_pushed_times::<SyncBankingConnectionJob>(2);

    let someone_elses = BankingConnection::factory().create().await?;
    sync(&someone_elses).await.assert_status(403);

    Ok(())
}

#[laravel::test(app = app_with_enable_banking)]
async fn disconnecting_keeps_the_accounts_as_manual_and_revokes_the_session(app: Application) -> laravel::Result<()> {
    let provider = http::fake().with("api.enablebanking.com/sessions/*", json!({}));
    let user = User::factory().onboarded().create().await?;
    let connection = connection_of(&user, BankingConnection::factory()).await?;
    let account = synced_account(&user, &connection, "ext-123").await?;
    let transaction = create!(Transaction::factory() { user_id: user.id, account_id: account.id }).await?;
    create!(AccountBalance::factory() { account_id: account.id }).await?;

    app.delete(format!("/settings/connections/{}", connection.id))
        .acting_as(&user)
        .json(json!({ "delete_accounts": false, "confirmation": null }))
        .await
        .assert_redirect_to("http://localhost/settings/connections");

    let revoked: Vec<(String, String)> = provider
        .sent()
        .iter()
        .map(|request| (request.method().to_string(), request.url().to_string()))
        .collect();
    assert_eq!(
        revoked,
        [(
            "DELETE".to_owned(),
            format!(
                "https://api.enablebanking.com/sessions/{}",
                connection.session_id.clone().unwrap_or_default()
            )
        )]
    );
    let connection = fresh(&connection).await?;
    assert_eq!(connection.status, BankingConnectionStatus::Revoked);
    assert!(connection.deleted_at.is_some());
    let account = fresh_account(&account).await?;
    assert!(account.banking_connection_id.is_none() && account.external_account_id.is_none());
    assert!(account.deleted_at.is_none());
    assert!(Transaction::find(transaction.id).await?.unwrap().deleted_at.is_none());
    assert_eq!(AccountBalance::query().count().await?, 1);

    Ok(())
}

#[laravel::test(app = app_with_enable_banking)]
async fn disconnecting_keeps_a_session_another_connection_still_uses(app: Application) -> laravel::Result<()> {
    let provider = http::fake().with("api.enablebanking.com/sessions/*", json!({}));
    let user = User::factory().onboarded().create().await?;
    let mut connection = connection_of(&user, BankingConnection::factory()).await?;
    update!(connection {
        session_id: Some("shared-session".to_owned())
    })
    .await?;
    let mut sibling = connection_of(&user, BankingConnection::factory()).await?;
    update!(sibling {
        session_id: Some("shared-session".to_owned())
    })
    .await?;
    let disconnect = async |connection: &BankingConnection| {
        app.delete(format!("/settings/connections/{}", connection.id))
            .acting_as(&user)
            .json(json!({ "delete_accounts": false }))
            .await
            .assert_redirect_to("http://localhost/settings/connections");
    };

    disconnect(&connection).await;
    provider.assert_nothing_sent();
    assert_eq!(fresh(&sibling).await?.status, BankingConnectionStatus::Active);

    // The last connection on the session is the one that revokes it.
    disconnect(&sibling).await;
    assert_eq!(provider.sent().len(), 1);
    assert!(provider.sent()[0].url().ends_with("/sessions/shared-session"));

    Ok(())
}

/// The connection's failure was logged as `message`, and no line has its session id, a credential.
fn assert_logged_without_session(logs: &Logs, connection: &BankingConnection, message: &str) {
    let session_id = connection.session_id.as_deref().expect("a session");
    let logged = [logs.at(Level::INFO), logs.at(Level::WARN), logs.at(Level::ERROR)].concat();
    assert!(
        logged.iter().any(|line| line.field("message") == Some(message)
            && line.field("connection_id") == Some(connection.id.to_string().as_str())),
        "{logged:?}"
    );
    assert!(
        logged
            .iter()
            .all(|line| line.fields.values().all(|value| !value.contains(session_id))),
        "{logged:?}"
    );
}

#[laravel::test(app = app_with_enable_banking)]
async fn a_session_that_fails_to_be_revoked_stays_out_of_the_logs(app: Application) -> laravel::Result<()> {
    let user = User::factory().onboarded().create().await?;
    for failure in [http::failed_connection(), 500.into()] {
        let _provider = http::fake().with("api.enablebanking.com/sessions/*", failure);
        let connection = connection_of(&user, BankingConnection::factory()).await?;
        let logs = Logs::capture();

        app.delete(format!("/settings/connections/{}", connection.id))
            .acting_as(&user)
            .json(json!({ "delete_accounts": false }))
            .await
            .assert_redirect_to("http://localhost/settings/connections");

        assert_logged_without_session(&logs, &connection, "Failed to revoke EnableBanking session");
    }

    Ok(())
}

#[laravel::test(app = app_with_enable_banking)]
async fn a_session_that_fails_to_be_read_stays_out_of_the_logs(app: Application) -> laravel::Result<()> {
    let _provider = http::fake().with("api.enablebanking.com/sessions/*", http::failed_connection());
    let user = User::factory().onboarded().create().await?;
    let connection = connection_of(&user, BankingConnection::factory()).await?;
    let logs = Logs::capture();

    app.get(format!(
        "/open-banking/connections/{}/accounts?refresh=1",
        connection.id
    ))
    .acting_as(&user)
    .await
    .assert_ok();
    assert_logged_without_session(&logs, &connection, "Failed to refresh EnableBanking session accounts");

    assert!(refused(&app, &user, &connection, "new-uid").await?.is_some());
    assert_logged_without_session(
        &logs,
        &connection,
        "Failed to read EnableBanking session accounts while mapping",
    );

    Ok(())
}

#[laravel::test(app = app_with_enable_banking)]
async fn disconnecting_an_api_key_connection_revokes_nothing(app: Application) -> laravel::Result<()> {
    let provider = http::fake();
    let user = User::factory().onboarded().create().await?;
    let connection = connection_of(
        &user,
        BankingConnection::factory().api_key_provider(BankingProvider::IndexaCapital),
    )
    .await?;
    let account = synced_account(&user, &connection, "IC-001").await?;

    app.delete(format!("/settings/connections/{}", connection.id))
        .acting_as(&user)
        .json(json!({ "delete_accounts": false }))
        .await
        .assert_redirect_to("http://localhost/settings/connections");

    provider.assert_nothing_sent();
    assert_eq!(fresh(&connection).await?.status, BankingConnectionStatus::Revoked);
    assert!(fresh_account(&account).await?.banking_connection_id.is_none());

    Ok(())
}

#[laravel::test(app = app_with_enable_banking)]
async fn disconnecting_deletes_the_accounts_once_the_user_confirms(app: Application) -> laravel::Result<()> {
    let _provider = http::fake().with("api.enablebanking.com/sessions/*", json!({}));
    let user = User::factory().onboarded().create().await?;
    let connection = connection_of(&user, BankingConnection::factory()).await?;
    let account = synced_account(&user, &connection, "ext-123").await?;
    let transaction = create!(Transaction::factory() { user_id: user.id, account_id: account.id }).await?;
    create!(AccountBalance::factory() { account_id: account.id }).await?;

    let unconfirmed = app
        .delete(format!("/settings/connections/{}", connection.id))
        .acting_as(&user)
        .json(json!({ "delete_accounts": true }))
        .await;
    unconfirmed.assert_status(422);
    assert!(fresh(&connection).await?.deleted_at.is_none());

    app.delete(format!("/settings/connections/{}", connection.id))
        .acting_as(&user)
        .json(json!({ "delete_accounts": true, "confirmation": "delete all" }))
        .await
        .assert_redirect_to("http://localhost/settings/connections");

    assert!(fresh_account(&account).await?.deleted_at.is_some());
    assert!(Transaction::find(transaction.id).await?.unwrap().deleted_at.is_some());
    assert_eq!(AccountBalance::query().count().await?, 0);

    let someone_elses = BankingConnection::factory().create().await?;
    app.delete(format!("/settings/connections/{}", someone_elses.id))
        .acting_as(&user)
        .json(json!({ "delete_accounts": false }))
        .await
        .assert_status(403);

    Ok(())
}

#[laravel::test(app = app_with_enable_banking)]
async fn the_mapping_page_offers_what_can_be_mapped(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let user = User::factory().onboarded().create().await?;
    let mut connection = connection_of(&user, BankingConnection::factory().awaiting_mapping()).await?;
    update!(connection {
        pending_accounts_data: Some(json!([
            { "uid": "uid-1", "currency": "EUR", "product": "CUENTA NOMINA" },
            { "currency": "EUR", "name": "Carte Visa" },
        ])),
    })
    .await?;
    let unconnected = create!(Account::factory() { user_id: user.id }).await?;

    let page = app
        .get(format!("/open-banking/connections/{}/map-accounts", connection.id))
        .acting_as(&user)
        .await
        .assert_inertia();
    assert_eq!(
        page.prop("bankAccounts")
            .and_then(|accounts| accounts[0]["uid"].as_str()),
        Some("uid-1")
    );
    assert_eq!(page.prop("unmappableAccountNames"), Some(&json!(["Carte Visa"])));
    assert_eq!(
        page.prop("existingAccounts")
            .and_then(|accounts| accounts[0]["id"].as_str()),
        Some(unconnected.id.to_string().as_str())
    );

    // Nothing the bank gave can be mapped: the connection is closed instead of left waiting.
    update!(connection {
        pending_accounts_data: Some(json!([{ "currency": "EUR", "name": "Carte Visa" }])),
    })
    .await?;
    let closed = app
        .get(format!("/open-banking/connections/{}/map-accounts", connection.id))
        .acting_as(&user)
        .await;
    closed.assert_redirect_to("http://localhost/settings/connections");
    assert_eq!(
        closed.session("error"),
        Some(&json!(
            "Your bank did not provide an identifier for any of its accounts, so they cannot be synced."
        ))
    );
    let connection = fresh(&connection).await?;
    assert_eq!(connection.status, BankingConnectionStatus::Active);
    assert!(connection.pending_accounts_data.is_none());
    queue.assert_nothing_pushed();

    app.get(format!("/open-banking/connections/{}/map-accounts", connection.id))
        .acting_as(&user)
        .await
        .assert_redirect_to("http://localhost/settings/connections");
    let someone_elses = BankingConnection::factory().awaiting_mapping().create().await?;
    app.get(format!("/open-banking/connections/{}/map-accounts", someone_elses.id))
        .acting_as(&user)
        .await
        .assert_status(403);

    Ok(())
}

#[laravel::test(app = app_with_enable_banking)]
async fn an_onboarding_user_chooses_on_the_accounts_hub(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let connection = connection_of(&user, BankingConnection::factory().awaiting_mapping()).await?;

    app.get(format!("/open-banking/connections/{}/map-accounts", connection.id))
        .acting_as(&user)
        .await
        .assert_redirect_to("http://localhost/onboarding?step=create-account");
    assert_eq!(Account::query().count().await?, 0);

    Ok(())
}

#[laravel::test(app = app_with_enable_banking)]
async fn mapping_creates_links_and_skips_as_the_user_chose(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let user = User::factory().onboarded().create().await?;
    let mut connection = connection_of(&user, BankingConnection::factory().awaiting_mapping()).await?;
    update!(connection {
        aspsp_name: "Test Bank",
        pending_accounts_data: Some(json!([
            { "uid": "new", "currency": "USD", "name": "Savings", "account_id": { "iban": "ES11" } },
            { "uid": "linked", "currency": "EUR", "account_id": { "iban": "ES22" } },
            { "uid": "skipped", "currency": "EUR" },
        ])),
    })
    .await?;
    let existing = create!(Account::factory() { user_id: user.id }).await?;

    app.post(format!("/open-banking/connections/{}/map-accounts", connection.id))
        .acting_as(&user)
        .json(json!({ "mappings": [
            { "bank_account_uid": "new", "action": "create" },
            { "bank_account_uid": "linked", "action": "link", "existing_account_id": existing.id },
            { "bank_account_uid": "skipped", "action": "skip" },
        ] }))
        .await
        .assert_redirect_to("http://localhost/settings/connections");

    let synced = Account::query()
        .filter(Account::banking_connection_id.eq(connection.id) & Account::not_deleted())
        .order_by(Account::external_account_id)
        .get()
        .await?;
    let synced: Vec<_> = synced
        .iter()
        .map(|account| {
            (
                account.external_account_id.clone(),
                account.iban.clone(),
                account.currency_code.clone(),
            )
        })
        .collect();
    assert_eq!(
        synced,
        [
            (
                Some("linked".to_owned()),
                Some("ES22".to_owned()),
                existing.currency_code.clone()
            ),
            (Some("new".to_owned()), Some("ES11".to_owned()), "USD".to_owned()),
        ]
    );
    let connection = fresh(&connection).await?;
    assert_eq!(connection.status, BankingConnectionStatus::Active);
    assert!(connection.pending_accounts_data.is_none());
    queue.assert_pushed_where::<SyncBankingConnectionJob>(|job| job.trigger == BankingSyncTrigger::AccountMapping);

    let refused = app
        .post(format!("/open-banking/connections/{}/map-accounts", connection.id))
        .acting_as(&user)
        .json(json!({ "mappings": [{ "bank_account_uid": "x", "action": "link" }] }))
        .await;
    refused.assert_status(422);
    assert_eq!(
        refused.json()["errors"]["mappings.0.existing_account_id"][0],
        "Choose the account you want to link to."
    );

    Ok(())
}

/// Posts the mapping, creating an account for everything the factory's bank offered.
async fn map(app: &Application, user: &User, connection: &BankingConnection) -> laravel::testing::TestResponse {
    let mappings: Vec<Value> = connection
        .mappable_pending_accounts()
        .iter()
        .map(|account| json!({ "bank_account_uid": account["uid"], "action": "create" }))
        .collect();

    app.post(format!("/open-banking/connections/{}/map-accounts", connection.id))
        .acting_as(user)
        .json(json!({ "mappings": mappings }))
        .await
}

#[laravel::test(app = app_with_enable_banking)]
async fn a_second_post_of_the_mapping_lands_with_the_first_and_does_nothing(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let user = User::factory().onboarded().create().await?;
    let connection = connection_of(&user, BankingConnection::factory().awaiting_mapping()).await?;

    for _ in 0..2 {
        map(&app, &user, &connection)
            .await
            .assert_redirect_to("http://localhost/settings/connections")
            .assert_session_has("success", "Bank account connected successfully.");
    }

    assert_eq!(connection.accounts().count().await?, 1);
    queue.assert_pushed_times::<SyncBankingConnectionJob>(1);

    Ok(())
}

/// Requests that overlap have each loaded the connection before either maps it.
#[laravel::test(app = app_with_enable_banking)]
async fn copies_loaded_before_the_mapping_do_not_map_again(_app: Application) -> laravel::Result<()> {
    let user = User::factory().not_onboarded().create().await?;
    let mut first = connection_of(&user, BankingConnection::factory().awaiting_mapping()).await?;
    let mut second = fresh(&first).await?;

    create_accounts_from_pending(&user, &mut first).await?;
    create_accounts_from_pending(&user, &mut second).await?;

    assert_eq!(first.accounts().count().await?, 1);
    assert_eq!(second.status, BankingConnectionStatus::Active);

    Ok(())
}

#[laravel::test(app = app_with_enable_banking)]
async fn a_stale_mapping_changes_nothing_on_a_connection_that_awaits_none(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let user = User::factory().onboarded().create().await?;

    for status in [
        BankingConnectionStatus::Pending,
        BankingConnectionStatus::Expired,
        BankingConnectionStatus::Error,
        BankingConnectionStatus::Revoked,
    ] {
        let mut connection = connection_of(&user, BankingConnection::factory().awaiting_mapping()).await?;
        update!(connection {
            status: status,
            error_message: Some("broken".to_owned()),
            consecutive_sync_failures: 2,
        })
        .await?;
        let before = fresh(&connection).await?;

        map(&app, &user, &connection)
            .await
            .assert_redirect_to("http://localhost/settings/connections")
            .assert_session_has("error", "Reconnect this bank to load its accounts again.");

        let after = fresh(&connection).await?;
        assert_eq!(after.status, status);
        assert_eq!(after.error_message, before.error_message, "{status:?}");
        assert_eq!(after.consecutive_sync_failures, 2, "{status:?}");
        assert_eq!(after.pending_accounts_data, before.pending_accounts_data, "{status:?}");
        assert_eq!(connection.accounts().count().await?, 0, "{status:?}");
    }
    queue.assert_nothing_pushed();

    Ok(())
}

#[laravel::test(app = app_with_enable_banking)]
async fn a_mapping_that_fails_halfway_leaves_no_accounts(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let user = User::factory().onboarded().create().await?;
    let connection = connection_of(&user, BankingConnection::factory().awaiting_mapping()).await?;
    support::fail_queries(|sql| sql.starts_with("update `banking_connections`"));

    map(&app, &user, &connection).await.assert_status(500);

    assert_eq!(connection.accounts().count().await?, 0);
    assert_eq!(
        fresh(&connection).await?.status,
        BankingConnectionStatus::AwaitingMapping
    );
    queue.assert_nothing_pushed();

    Ok(())
}

#[laravel::test(app = app_with_enable_banking)]
async fn refreshing_offers_the_bank_accounts_nothing_syncs_yet(app: Application) -> laravel::Result<()> {
    let _provider = http::fake()
        .with(
            "api.enablebanking.com/sessions/*",
            json!({ "status": "AUTHORIZED", "accounts": ["synced-uid", "sibling-uid", "new-uid"] }),
        )
        .with(
            "api.enablebanking.com/accounts/new-uid/details",
            json!({ "uid": "new-uid", "account_id": { "iban": "ES99" }, "currency": "EUR", "name": "Savings" }),
        );
    let user = User::factory().onboarded().create().await?;
    let connection = connection_of(&user, BankingConnection::factory()).await?;
    let sibling = connection_of(&user, BankingConnection::factory()).await?;
    synced_account(&user, &connection, "synced-uid").await?;
    synced_account(&user, &sibling, "sibling-uid").await?;

    let page = app
        .get(format!("/open-banking/connections/{}/accounts", connection.id))
        .acting_as(&user)
        .await
        .assert_inertia();
    assert_eq!(page.prop("discoveredAccounts"), Some(&Value::Null));
    assert_eq!(
        page.prop("syncedAccounts").and_then(Value::as_array).map(Vec::len),
        Some(1)
    );

    let page = app
        .get(format!(
            "/open-banking/connections/{}/accounts?refresh=1",
            connection.id
        ))
        .acting_as(&user)
        .await
        .assert_inertia();
    assert_eq!(
        page.prop("discoveredAccounts"),
        Some(&json!([{ "uid": "new-uid", "name": "Savings", "currency": "EUR", "iban": "ES99" }]))
    );

    Ok(())
}

#[laravel::test(app = app_with_enable_banking)]
async fn one_bank_account_moves_between_accounts_and_stops_syncing(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let provider = http::fake().with(
        "api.enablebanking.com/sessions/*",
        json!({ "status": "AUTHORIZED", "accounts": ["uid-2", "uid-3"] }),
    );
    let user = User::factory().onboarded().create().await?;
    let connection = connection_of(&user, BankingConnection::factory()).await?;
    let previous = synced_account(&user, &connection, "uid-1").await?;
    let target = create!(Account::factory() { user_id: user.id, r#type: AccountType::Checking }).await?;
    let back_to = "http://localhost/open-banking/manage";
    let map = async |body: Value| {
        app.post(format!("/open-banking/connections/{}/accounts/map", connection.id))
            .acting_as(&user)
            .header("referer", back_to)
            .json(body)
            .await
    };

    map(json!({ "bank_account_uid": "uid-1", "action": "link", "existing_account_id": target.id }))
        .await
        .assert_redirect_to(back_to);
    assert!(fresh_account(&previous).await?.banking_connection_id.is_none());
    let target = fresh_account(&target).await?;
    assert_eq!(target.external_account_id.as_deref(), Some("uid-1"));
    assert!(target.linked_at.is_some());
    queue.assert_pushed_where::<SyncBankingConnectionJob>(|job| job.trigger == BankingSyncTrigger::AccountLinked);
    assert!(provider.sent().is_empty(), "moving an account doesn't ask the bank");

    map(json!({ "bank_account_uid": "uid-2", "action": "create", "currency": "XXX" }))
        .await
        .assert_redirect_to(back_to);
    let created = Account::query()
        .filter(Account::external_account_id.eq("uid-2"))
        .first()
        .await?
        .expect("the new account");
    assert_eq!(created.name, format!("{} Account", connection.aspsp_name));
    assert_eq!(created.r#type, AccountType::Checking);

    let property = create!(Account::factory().real_estate() { user_id: user.id }).await?;
    map(json!({ "bank_account_uid": "uid-3", "action": "link", "existing_account_id": property.id }))
        .await
        .assert_status(422);

    let unlinked = app
        .post(format!(
            "/open-banking/connections/{}/accounts/{}/unlink",
            connection.id, target.id
        ))
        .acting_as(&user)
        .header("referer", back_to)
        .await;
    unlinked.assert_redirect_to(back_to);
    assert_eq!(
        unlinked.session("success"),
        Some(&json!("Account is no longer syncing. It is now a manual account."))
    );
    let target = fresh_account(&target).await?;
    assert!(target.banking_connection_id.is_none() && target.deleted_at.is_none());
    app.post(format!(
        "/open-banking/connections/{}/accounts/{}/unlink",
        connection.id, target.id
    ))
    .acting_as(&user)
    .await
    .assert_status(404);

    Ok(())
}

/// Posts a new bank account to a connection, and what the user is told when it is refused.
async fn refused(
    app: &Application,
    user: &User,
    connection: &BankingConnection,
    uid: &str,
) -> laravel::Result<Option<Value>> {
    let response = app
        .post(format!("/open-banking/connections/{}/accounts/map", connection.id))
        .acting_as(user)
        .header("accept", "application/json")
        .json(json!({ "bank_account_uid": uid, "action": "create", "name": "Checking", "currency": "XXX" }))
        .await;
    if response.status().is_redirection() {
        return Ok(None);
    }
    response.assert_status(422);
    assert!(
        !Account::query()
            .filter(Account::banking_connection_id.eq(connection.id) & Account::external_account_id.eq(uid))
            .exists()
            .await?
    );

    Ok(Some(
        serde_json::from_str::<Value>(&response.text())?["errors"]["bank_account_uid"][0].clone(),
    ))
}

#[laravel::test(app = app_with_enable_banking)]
async fn only_bank_accounts_the_session_covers_can_be_added(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let user = User::factory().onboarded().create().await?;
    let connection = connection_of(&user, BankingConnection::factory()).await?;
    let sibling = connection_of(&user, BankingConnection::factory()).await?;
    synced_account(&user, &sibling, "sibling-uid").await?;
    let not_covered = Some(json!("This bank account is not part of this connection."));

    let _provider = http::fake().with(
        "api.enablebanking.com/sessions/*",
        json!({ "status": "AUTHORIZED", "accounts": ["old-uid"], "accounts_data": [{ "uid": "data-uid" }] }),
    );
    for uid in ["other-uid", "sibling-uid", "old-uid"] {
        assert_eq!(refused(&app, &user, &connection, uid).await?, not_covered, "{uid}");
    }
    queue.assert_nothing_pushed();
    assert_eq!(refused(&app, &user, &connection, "data-uid").await?, None);
    queue.assert_pushed_where::<SyncBankingConnectionJob>(|job| job.trigger == BankingSyncTrigger::AccountLinked);

    Ok(())
}

#[laravel::test(app = app_with_enable_banking)]
async fn adding_a_bank_account_needs_a_session_that_can_be_read(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let provider = http::fake().with("api.enablebanking.com/sessions/*", 500);
    let user = User::factory().onboarded().create().await?;

    let mut without_session = connection_of(&user, BankingConnection::factory()).await?;
    update!(without_session {
        session_id: None::<String>
    })
    .await?;
    assert_eq!(
        refused(&app, &user, &without_session, "new-uid").await?,
        Some(json!("This bank account is not part of this connection."))
    );
    let expired = connection_of(&user, BankingConnection::factory().expired()).await?;
    assert_eq!(
        refused(&app, &user, &expired, "new-uid").await?,
        Some(json!("Reconnect this bank to add accounts from it."))
    );
    assert!(provider.sent().is_empty());

    let unreachable = connection_of(&user, BankingConnection::factory()).await?;
    assert_eq!(
        refused(&app, &user, &unreachable, "new-uid").await?,
        Some(json!(
            "We could not check this account with your bank right now. Please try again in a few minutes."
        ))
    );

    Ok(())
}
