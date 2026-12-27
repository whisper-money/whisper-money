//! New credentials for an API-key connection from Settings (`ConnectionController::updateCredentials`).
//! The provider is faked: no test reaches it.

use app::enums::{BankingConnectionStatus, BankingProvider, BankingSyncTrigger};
use app::jobs::banking::SyncBankingConnectionJob;
use app::models::{BankingConnection, User};
use laravel::http::client as http;
use laravel::model::create;
use laravel::queue;
use laravel::testing::prelude::*;
use serde_json::json;

async fn connection_of(user: &User, provider: BankingProvider) -> laravel::Result<BankingConnection> {
    create!(BankingConnection::factory().api_key_provider(provider) {
        user_id: user.id,
        status: BankingConnectionStatus::Error,
        error_message: Some("Authentication failed.".to_owned()),
        consecutive_sync_failures: 4,
    })
    .await
}

async fn reloaded(connection: &BankingConnection) -> laravel::Result<BankingConnection> {
    Ok(BankingConnection::query()
        .filter(BankingConnection::id.eq(connection.id))
        .first()
        .await?
        .expect("the connection"))
}

#[laravel::test]
async fn new_credentials_the_provider_accepts_revive_the_connection_and_sync_it(
    app: Application,
) -> laravel::Result<()> {
    let queue = queue::fake();
    let user = User::factory().onboarded().create().await?;
    let connection = connection_of(&user, BankingProvider::IndexaCapital).await?;
    let indexa = http::fake().with("api.indexacapital.com/users/me", json!({ "accounts": [] }));

    app.patch(format!("/settings/connections/{}/credentials", connection.id))
        .acting_as(&user)
        .from("/settings/connections")
        .form([("api_token", "  new-token-value-12345  ")])
        .await
        .assert_redirect_to("http://localhost/settings/connections")
        .assert_session_has("success", "Credentials updated. Sync started.");

    assert!(indexa.sent()[0].has_header("x-auth-token", "new-token-value-12345"));
    let connection = reloaded(&connection).await?;
    assert_eq!(
        connection.api_token.as_ref().map(|token| token.as_str()),
        Some("new-token-value-12345")
    );
    assert_eq!(connection.status, BankingConnectionStatus::Active);
    assert_eq!(
        (connection.error_message, connection.consecutive_sync_failures),
        (None, 0)
    );
    let pushed = queue.pushed::<SyncBankingConnectionJob>();
    assert_eq!(pushed.len(), 1);
    assert_eq!(pushed[0].trigger, BankingSyncTrigger::CredentialsUpdated);

    Ok(())
}

#[laravel::test]
async fn credentials_the_provider_refuses_are_not_kept(app: Application) -> laravel::Result<()> {
    let user = User::factory().onboarded().create().await?;
    let connection = connection_of(&user, BankingProvider::Wise).await?;
    let _wise = http::fake().with(
        "*",
        http::response().status(401).json(json!({ "error": "invalid_token" })),
    );

    app.patch(format!("/settings/connections/{}/credentials", connection.id))
        .acting_as(&user)
        .from("/settings/connections")
        .form([("api_token", "wise-token-123456")])
        .await
        .assert_redirect_back_with_errors(&["credentials"]);

    let after = reloaded(&connection).await?;
    assert_eq!(
        after.api_token.as_ref().map(|token| token.as_str()),
        connection.api_token.as_ref().map(|token| token.as_str())
    );
    assert_eq!(after.status, BankingConnectionStatus::Error);

    Ok(())
}

#[laravel::test]
async fn only_the_owner_updates_credentials_and_only_of_an_api_key_connection(app: Application) -> laravel::Result<()> {
    let user = User::factory().onboarded().create().await?;
    let other = User::factory().onboarded().create().await?;
    let theirs = connection_of(&other, BankingProvider::IndexaCapital).await?;
    let bank = create!(BankingConnection::factory() { user_id: user.id }).await?;

    app.patch(format!("/settings/connections/{}/credentials", theirs.id))
        .acting_as(&user)
        .form([("api_token", "some-token-value-12345")])
        .await
        .assert_forbidden();
    app.patch(format!("/settings/connections/{}/credentials", bank.id))
        .acting_as(&user)
        .from("/settings/connections")
        .form([("api_token", "some-token-value-12345")])
        .await
        .assert_redirect_back_with_errors(&["credentials"]);

    Ok(())
}
