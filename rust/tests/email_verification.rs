use app::events::Verified;
use app::http::handlers::auth::email_verification;
use app::models::User;
use app::notifications::{VerifyEmailNotification, email_hash};
use laravel::event;
use laravel::notification;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::{Timestamp, ToSpan};
use serde_json::json;

/// The `APP_KEY` the PHP app signed the fixture links below with.
const FIXTURE_KEY: &str = "base64:d2hpc3Blci1tb25leS1wYXJpdHktZml4dHVyZS1rZXk=";
const FIXTURE_USER: &str = "0193a5b8-0000-7000-8000-000000000001";
const FIXTURE_EMAIL: &str = "fixture@example.com";
/// 2100-01-01, the links' `expires`.
const FIXTURE_EXPIRES: i64 = 4_102_444_800;

/// `URL::temporarySignedRoute('verification.verify.public', …)`, as PHP signed it with
/// [`FIXTURE_KEY`] for [`FIXTURE_USER`] at `http://localhost`.
const LEGACY_SIGNED_PUBLIC_LINK: &str = "http://localhost/verify-email/0193a5b8-0000-7000-8000-000000000001/47878acdae19469d6c74e052b9b17c316a60dc00?expires=4102444800&signature=6ba577ff382edbe2b03b3f2f7b4f35da880a712f7b1a4c842a87d112429661b5";

/// The same, for Fortify's `verification.verify`.
const LEGACY_SIGNED_LINK: &str = "http://localhost/email/verify/0193a5b8-0000-7000-8000-000000000001/47878acdae19469d6c74e052b9b17c316a60dc00?expires=4102444800&signature=1c0beb8c1362db4d9eb2a5601c33b2a0af223e2b92ba66d6014d3b45644453a4";

fn app_with_the_fixture_key() -> Application {
    app::testing::configure()
        .with_env("APP_KEY", FIXTURE_KEY)
        .with_env("APP_URL", "http://localhost")
        .create()
}

async fn fixture_user() -> laravel::Result<User> {
    let id: Uuid = FIXTURE_USER.parse().expect("a UUID");

    User::factory()
        .unverified()
        .state(move |user, _| user.id(id).email(FIXTURE_EMAIL))
        .create()
        .await
}

async fn is_verified(user: &User) -> laravel::Result<bool> {
    Ok(User::find(user.id)
        .await?
        .expect("the user exists")
        .email_verified_at
        .is_some())
}

fn public_link(user: &User) -> laravel::Result<String> {
    laravel::url::temporary_signed_route(
        email_verification::verify_public,
        60.minutes(),
        [("id", user.id.to_string()), ("hash", email_hash(&user.email))],
    )
}

fn signed_in_link(user: &User, hash: &str) -> laravel::Result<String> {
    laravel::url::temporary_signed_route(
        email_verification::verify,
        60.minutes(),
        [("id", user.id.to_string()), ("hash", hash.to_owned())],
    )
}

#[laravel::test(app = app_with_the_fixture_key)]
async fn a_legacy_signed_link_verifies_the_email(app: Application) -> laravel::Result<()> {
    let user = fixture_user().await?;
    let events = event::fake();

    app.get(LEGACY_SIGNED_PUBLIC_LINK)
        .await
        .assert_redirect_to("http://localhost/login")
        .assert_session_has("status", json!("Your email has been verified. You can now sign in."));

    events.assert_dispatched::<Verified>();
    assert!(is_verified(&user).await?);

    Ok(())
}

#[laravel::test(app = app_with_the_fixture_key)]
async fn a_legacy_fortify_link_verifies_the_signed_in_user(app: Application) -> laravel::Result<()> {
    let user = fixture_user().await?;

    app.get(LEGACY_SIGNED_LINK)
        .acting_as(&user)
        .await
        .assert_redirect_to("http://localhost/dashboard?verified=1");

    assert!(is_verified(&user).await?);

    Ok(())
}

#[laravel::test(app = app_with_the_fixture_key)]
async fn a_link_is_signed_as_the_legacy_one(_app: Application) -> laravel::Result<()> {
    let expires = Timestamp::from_second(FIXTURE_EXPIRES).expect("a valid time");
    let link = laravel::url::temporary_signed_route(
        email_verification::verify_public,
        expires,
        [("id", FIXTURE_USER.to_owned()), ("hash", email_hash(FIXTURE_EMAIL))],
    )?;

    assert_eq!(link, LEGACY_SIGNED_PUBLIC_LINK);

    Ok(())
}

#[laravel::test(app = app_with_the_fixture_key)]
async fn a_tampered_link_is_forbidden(app: Application) -> laravel::Result<()> {
    let user = fixture_user().await?;

    for link in [
        LEGACY_SIGNED_PUBLIC_LINK.replace("expires=4102444800", "expires=4102444801"),
        LEGACY_SIGNED_PUBLIC_LINK.replace("signature=6", "signature=7"),
        LEGACY_SIGNED_PUBLIC_LINK
            .split('?')
            .next()
            .unwrap_or_default()
            .to_owned(),
    ] {
        app.get(link).await.assert_forbidden();
    }

    assert!(!is_verified(&user).await?);

    Ok(())
}

/// Port of `VerificationNotificationTest`'s "verification email links to the public signed route".
#[laravel::test]
async fn verification_email_links_to_the_public_signed_route(_app: Application) -> laravel::Result<()> {
    let user = User::factory().unverified().create().await?;

    let notification = VerifyEmailNotification::for_user(&user).await?;

    assert!(
        notification
            .url
            .contains(&format!("/verify-email/{}/{}", user.id, email_hash(&user.email)))
    );
    assert!(notification.url.contains("signature="));

    Ok(())
}

#[laravel::test]
async fn the_public_link_sends_the_user_it_was_for_on_to_the_app(app: Application) -> laravel::Result<()> {
    let user = User::factory().unverified().create().await?;

    app.get(public_link(&user)?)
        .acting_as(&user)
        .await
        .assert_redirect_to("http://localhost/dashboard?verified=1");

    assert!(is_verified(&user).await?);

    Ok(())
}

#[laravel::test]
async fn the_public_link_refuses_a_wrong_hash(app: Application) -> laravel::Result<()> {
    let user = User::factory().unverified().create().await?;
    let link = laravel::url::temporary_signed_route(
        email_verification::verify_public,
        60.minutes(),
        [("id", user.id.to_string()), ("hash", email_hash("wrong-email"))],
    )?;

    app.get(link).await.assert_forbidden();

    assert!(!is_verified(&user).await?);

    Ok(())
}

#[laravel::test]
async fn an_already_verified_user_is_not_verified_again(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let events = event::fake();

    app.get(public_link(&user)?)
        .await
        .assert_redirect_to("http://localhost/login");

    events.assert_not_dispatched::<Verified>();

    Ok(())
}

#[laravel::test]
async fn the_signed_in_link_refuses_another_users_link_or_hash(app: Application) -> laravel::Result<()> {
    let user = User::factory().unverified().create().await?;
    let other = User::factory().unverified().create().await?;

    app.get(signed_in_link(&other, &email_hash(&other.email))?)
        .acting_as(&user)
        .await
        .assert_forbidden();
    app.get(signed_in_link(&user, &email_hash("wrong-email"))?)
        .acting_as(&user)
        .await
        .assert_forbidden();

    assert!(!is_verified(&user).await?);
    assert!(!is_verified(&other).await?);

    Ok(())
}

#[laravel::test]
async fn the_signed_in_link_needs_a_signed_in_user(app: Application) -> laravel::Result<()> {
    let user = User::factory().unverified().create().await?;

    app.get(signed_in_link(&user, &email_hash(&user.email))?)
        .await
        .assert_redirect_to("http://localhost/register");

    Ok(())
}

#[laravel::test]
async fn the_notice_renders_for_an_unverified_user(app: Application) -> laravel::Result<()> {
    let user = User::factory().unverified().create().await?;

    app.get("/email/verify")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("auth/verify-email")
        .equals("status", json!(null));

    Ok(())
}

#[laravel::test]
async fn the_notice_sends_a_verified_user_to_the_dashboard(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    app.get("/email/verify")
        .acting_as(&user)
        .await
        .assert_redirect_to("http://localhost/dashboard");

    Ok(())
}

#[laravel::test]
async fn a_new_link_is_sent_on_request(app: Application) -> laravel::Result<()> {
    let user = User::factory().unverified().create().await?;
    let notifications = notification::fake();

    app.post("/email/verification-notification")
        .acting_as(&user)
        .await
        .assert_redirect()
        .assert_session_has("status", json!("verification-link-sent"));

    notifications.assert_sent_to_where::<VerifyEmailNotification>(&user, |sent| {
        sent.mail().is_some_and(|email| {
            email.subject() == "Verify Your Email - Whisper Money"
                && email.text().is_some_and(|text| text.contains("/verify-email/"))
        })
    });

    Ok(())
}

#[laravel::test]
async fn a_verified_user_gets_no_new_link(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let notifications = notification::fake();

    app.post("/email/verification-notification")
        .acting_as(&user)
        .json(json!({}))
        .await
        .assert_no_content();

    notifications.assert_nothing_sent();

    Ok(())
}

#[laravel::test]
async fn new_users_are_sent_the_link_when_they_sign_up(app: Application) -> laravel::Result<()> {
    let notifications = notification::fake();

    app.post("/register")
        .form([
            ("name", "Test User"),
            ("email", "new@example.com"),
            ("password", "password"),
            ("password_confirmation", "password"),
        ])
        .await
        .assert_redirect();

    let user = User::first_where(User::email.eq("new@example.com"))
        .await?
        .expect("the user signed up");
    notifications.assert_sent_to::<VerifyEmailNotification>(&user);

    Ok(())
}

#[laravel::test(app = app::testing::with_guarded_pages)]
async fn the_verified_middleware_sends_unverified_users_to_the_notice(app: Application) -> laravel::Result<()> {
    let unverified = User::factory().unverified().create().await?;
    let verified = User::factory().create().await?;

    app.get("/_guarded/verified")
        .acting_as(&unverified)
        .await
        .assert_redirect_to("http://localhost/email/verify")
        .assert_session_has("url.intended", json!("http://localhost/_guarded/verified"));
    app.get("/_guarded/verified")
        .acting_as(&unverified)
        .header("Accept", "application/json")
        .await
        .assert_forbidden()
        .assert_json(json!({ "message": "Your email address is not verified." }));
    app.get("/_guarded/verified").acting_as(&verified).await.assert_ok();

    Ok(())
}
