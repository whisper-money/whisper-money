//! `resend:sync` and the listener that adds a verified user to the Resend contacts, ported from
//! `tests/Feature/ResendSyncCommandTest.php` and
//! `tests/Feature/Listeners/SyncUserToResendListenerTest.php`. The Resend API is faked.

use app::events::Verified;
use app::models::User;
use laravel::http::client as http;
use laravel::model::create;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

fn with_resend_key() -> Application {
    app::testing::configure()
        .with_env("RESEND_API_KEY", "test-api-key")
        .create()
}

fn without_resend_key() -> Application {
    app::testing::configure().with_env("RESEND_API_KEY", "").create()
}

fn sent_bodies(provider: &http::HttpFake) -> Vec<Value> {
    provider.sent().iter().map(http::Request::data).collect()
}

#[laravel::test(app = with_resend_key)]
async fn resend_sync_syncs_all_users_to_resend(app: Application) -> laravel::Result<()> {
    for index in 0..3 {
        create!(User::factory() { email: format!("user{index}@whisper.test") }).await?;
    }
    let provider = http::fake()
        .prevent_stray_requests()
        .with("api.resend.com/contacts", json!({"object": "contact", "id": "c_1"}));

    app.command("resend:sync")
        .await
        .assert_output_contains("Syncing 3 users to Resend...")
        .assert_output_contains("Synced 3 users to Resend.")
        .assert_successful();

    provider.assert_sent_count(3);
    provider.assert_sent(|request| {
        request.url() == "https://api.resend.com/contacts" && request.has_header("Authorization", "Bearer test-api-key")
    });

    Ok(())
}

#[laravel::test(app = without_resend_key)]
async fn resend_sync_fails_when_api_key_is_not_configured(app: Application) -> laravel::Result<()> {
    create!(User::factory() {}).await?;
    let provider = http::fake().prevent_stray_requests();

    app.command("resend:sync")
        .await
        .assert_output_contains("Resend API key not configured.")
        .assert_failed();

    provider.assert_nothing_sent();

    Ok(())
}

#[laravel::test(app = with_resend_key)]
async fn resend_sync_handles_empty_users(app: Application) -> laravel::Result<()> {
    app.command("resend:sync")
        .await
        .assert_output_contains("No users to sync.")
        .assert_successful();

    Ok(())
}

#[laravel::test(app = with_resend_key)]
async fn sends_the_name_split_at_its_first_space_and_skips_deleted_users(app: Application) -> laravel::Result<()> {
    create!(User::factory() { name: "Jean Claude Van".to_owned(), email: "jean@whisper.test".to_owned() }).await?;
    create!(User::factory() { name: "Cher".to_owned(), email: "cher@whisper.test".to_owned() }).await?;
    create!(User::factory() { email: "gone@whisper.test".to_owned(), deleted_at: Some(laravel::now().timestamp()) })
        .await?;
    let provider = http::fake()
        .prevent_stray_requests()
        .with("api.resend.com/contacts", json!({"id": "c_1"}));

    app.command("resend:sync").await.assert_successful();

    let mut bodies = sent_bodies(&provider);
    bodies.sort_by_key(|body| body["email"].to_string());
    assert_eq!(
        bodies,
        [
            json!({"email": "cher@whisper.test", "first_name": "Cher", "last_name": "", "unsubscribed": false}),
            json!({"email": "jean@whisper.test", "first_name": "Jean", "last_name": "Claude Van", "unsubscribed": false}),
        ]
    );

    Ok(())
}

#[laravel::test(app = with_resend_key)]
async fn reports_each_contact_resend_refuses_and_fails(app: Application) -> laravel::Result<()> {
    create!(User::factory() { email: "refused@whisper.test".to_owned() }).await?;
    let _provider = http::fake().prevent_stray_requests().with(
        "api.resend.com/contacts",
        http::response()
            .status(422)
            .json(json!({"statusCode": 422, "name": "validation_error", "message": "Invalid `email` field."})),
    );

    app.command("resend:sync")
        .await
        .assert_output_contains("Failed to sync refused@whisper.test: Invalid `email` field.")
        .assert_output_contains("Synced 0 users to Resend.")
        .assert_output_contains("Failed to sync 1 users.")
        .assert_failed();

    Ok(())
}

#[laravel::test(app = with_resend_key)]
async fn stops_when_resend_answers_with_something_that_is_not_an_object(app: Application) -> laravel::Result<()> {
    create!(User::factory() {}).await?;
    let _provider = http::fake()
        .prevent_stray_requests()
        .with("api.resend.com/contacts", http::response().json(json!("s")));

    app.command("resend:sync")
        .await
        .assert_failed()
        .assert_error_output_contains("Return value must be of type array, string returned")
        .assert_output_missing("Synced");

    Ok(())
}

#[laravel::test(app = with_resend_key)]
async fn user_is_synced_to_resend_contacts(_app: Application) -> laravel::Result<()> {
    let user =
        create!(User::factory() { name: "Steve Wozniak".to_owned(), email: "steve@example.com".to_owned() }).await?;
    let provider = http::fake()
        .prevent_stray_requests()
        .with("api.resend.com/contacts", json!({"id": "c_1"}));

    Verified { user }.dispatch().await?;

    assert_eq!(
        sent_bodies(&provider),
        [json!({"email": "steve@example.com", "first_name": "Steve", "last_name": "Wozniak", "unsubscribed": false})]
    );

    Ok(())
}

#[laravel::test(app = without_resend_key)]
async fn listener_skips_sync_when_api_key_is_not_configured(_app: Application) -> laravel::Result<()> {
    let user = create!(User::factory() {}).await?;
    let provider = http::fake().prevent_stray_requests();

    Verified { user }.dispatch().await?;

    provider.assert_nothing_sent();

    Ok(())
}

#[laravel::test(app = with_resend_key)]
async fn a_user_who_left_before_the_listener_ran_is_not_synced(_app: Application) -> laravel::Result<()> {
    let user = create!(User::factory() { deleted_at: Some(laravel::now().timestamp()) }).await?;
    let provider = http::fake().prevent_stray_requests();

    Verified { user }.dispatch().await?;

    provider.assert_nothing_sent();

    Ok(())
}
