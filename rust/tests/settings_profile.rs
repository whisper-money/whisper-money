//! `App\Http\Controllers\Settings\ProfileController@destroy` and `User::markAsDeleted()`, ported from
//! the in-process tests of `tests/Feature/Settings/ProfileUpdateTest.php`, which mock
//! `CancelSubscriptionNow`, and `SettingsGuestAccessTest.php`.

use app::models::concerns::SoftDeletes;
use app::models::{Dashboard, Subscription, User, WidgetDefinition};
use laravel::http::client as http;
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::time::ToSpan;
use serde_json::json;

fn app_with_subscriptions() -> Application {
    app::testing::configure()
        .with_env("SUBSCRIPTIONS_ENABLED", "true")
        .with_env("STRIPE_SECRET", "sk_test_fake")
        .create()
}

async fn unpaid_subscriber(status: &str) -> laravel::Result<(User, Subscription)> {
    let user = User::factory().subscribed(status).create().await?;
    let mut subscription = Subscription::first_where(Subscription::user_id.eq(user.id))
        .await?
        .expect("the subscription");
    update!(subscription {
        trial_ends_at: laravel::now().minus(3.days()).timestamp()
    })
    .await?;

    Ok((user, subscription))
}

async fn is_deleted(user: &User) -> laravel::Result<bool> {
    Ok(User::find(user.id).await?.expect("the user").is_deleted())
}

#[laravel::test(app = app_with_subscriptions)]
async fn deleting_the_account_cancels_a_subscription_whose_payment_failed(app: Application) -> laravel::Result<()> {
    for status in ["past_due", "unpaid", "incomplete"] {
        let (user, subscription) = unpaid_subscriber(status).await?;

        app.delete("/settings/profile")
            .acting_as(&user)
            .form([("password", "password")])
            .await
            .assert_redirect_to("http://localhost/");

        assert!(is_deleted(&user).await?, "{status}");
        let subscription = Subscription::find(subscription.id).await?.expect("the subscription");
        assert_eq!(subscription.stripe_status, "canceled", "{status}");
        assert!(subscription.ends_at.is_some(), "{status}");
    }

    Ok(())
}

#[laravel::test(app = app_with_subscriptions)]
async fn a_wrong_password_leaves_the_unpaid_subscription_alone(app: Application) -> laravel::Result<()> {
    let (user, subscription) = unpaid_subscriber("unpaid").await?;

    app.delete("/settings/profile")
        .acting_as(&user)
        .from("http://localhost/settings/delete-account")
        .form([("password", "wrong-password")])
        .await
        .assert_redirect_back_with_errors(&["password"]);

    assert!(!is_deleted(&user).await?);
    let subscription = Subscription::find(subscription.id).await?.expect("the subscription");
    assert_eq!(subscription.stripe_status, "unpaid");

    Ok(())
}

#[laravel::test(app = app_with_subscriptions)]
async fn the_account_is_kept_when_stripe_cannot_cancel_the_unpaid_subscription(
    app: Application,
) -> laravel::Result<()> {
    let _stripe = http::fake().with(
        "*",
        http::response()
            .status(500)
            .json(json!({ "error": { "message": "Down" } })),
    );
    let (mut user, subscription) = unpaid_subscriber("unpaid").await?;
    update!(user {
        stripe_id: "cus_delete_test"
    })
    .await?;

    app.delete("/settings/profile")
        .acting_as(&user)
        .from("http://localhost/settings/delete-account")
        .form([("password", "password")])
        .await
        .assert_redirect_back_with_errors(&["subscription"]);

    assert!(!is_deleted(&user).await?);
    let subscription = Subscription::find(subscription.id).await?.expect("the subscription");
    assert_eq!(subscription.stripe_status, "unpaid");

    Ok(())
}

#[laravel::test]
async fn deleting_the_account_frees_its_email_and_drops_its_dashboards(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let dashboard = create!(Dashboard::factory() { user_id: user.id }).await?;
    let widget = create!(WidgetDefinition::factory() { user_id: user.id }).await?;

    app.delete("/settings/profile")
        .acting_as(&user)
        .form([("password", "password")])
        .await
        .assert_redirect_to("http://localhost/")
        .assert_guest();

    let deleted = User::find(user.id).await?.expect("the user");
    assert!(deleted.is_deleted());
    assert!(deleted.email.ends_with(&format!("_{}", user.email)));
    assert!(Dashboard::find(dashboard.id).await?.is_none());
    assert!(WidgetDefinition::find(widget.id).await?.is_none());

    Ok(())
}

#[laravel::test]
async fn guests_are_sent_to_register_from_a_settings_endpoint(app: Application) -> laravel::Result<()> {
    let paths = [
        "/settings/chart-color-scheme",
        "/settings/notifications",
        "/settings/net-worth-chart-loan-preference",
        "/settings/net-worth-chart-real-estate-preference",
        "/settings/timezone",
    ];

    for path in paths {
        app.patch(path).await.assert_redirect_to("http://localhost/register");
    }

    Ok(())
}

/// `block-shared`: the accounts whose password is public can neither delete themselves, nor change
/// the password or the login everybody shares.
#[laravel::test]
async fn the_shared_accounts_cannot_delete_themselves_or_change_their_login(app: Application) -> laravel::Result<()> {
    for email in ["demo@whisper.money", "prensa@whisper.money"] {
        let user = create!(User::factory() { email: email }).await?;

        app.delete("/settings/profile")
            .acting_as(&user)
            .from("http://localhost/settings/delete-account")
            .form([("password", "password")])
            .await
            .assert_redirect_back_with_errors(&["demo"]);
        app.put("/settings/password")
            .acting_as(&user)
            .from("http://localhost/settings/password")
            .form([
                ("current_password", "password"),
                ("password", "new-password"),
                ("password_confirmation", "new-password"),
            ])
            .await
            .assert_redirect_back_with_errors(&["demo"]);

        assert!(!is_deleted(&user).await?, "{email}");
    }

    Ok(())
}

/// The `password-confirmation` limiter: six attempts a minute at changing the login with a
/// password, then an error on `password` without checking it.
#[laravel::test]
async fn changing_the_email_address_is_throttled_after_six_attempts(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let attempt = || {
        app.patch("/settings/profile")
            .acting_as(&user)
            .from("http://localhost/settings/account")
            .form([
                ("name", "Test User"),
                ("email", "new@example.com"),
                ("currency_code", "EUR"),
                ("password", "wrong-password"),
            ])
    };

    for _ in 0..6 {
        attempt()
            .await
            .assert_session_has("errors.default.password", json!(["The password is incorrect."]));
    }
    // PHP's fixed window: the wait is what is left of the minute the first attempt opened.
    let throttled = attempt().await;
    let message = throttled
        .session("errors")
        .and_then(|errors| errors["default"]["password"][0].as_str())
        .unwrap_or_default();
    assert!(
        ["59", "60"]
            .map(|seconds| format!("Too many attempts. Try again in {seconds} seconds."))
            .contains(&message.to_owned()),
        "{message}"
    );

    Ok(())
}

#[laravel::test]
async fn changing_the_password_keeps_the_user_signed_in(app: Application) -> laravel::Result<()> {
    let user = User::factory().without_two_factor().create().await?;
    let device = app
        .post("/login")
        .form([("email", user.email.as_str()), ("password", "password")])
        .await;

    let response = app
        .put("/settings/password")
        .with_cookies_from(&device)
        .from("http://localhost/settings/password")
        .form([
            ("current_password", "password"),
            ("password", "new-password"),
            ("password_confirmation", "new-password"),
        ])
        .await;
    response.assert_redirect_to("http://localhost/settings/password");

    app.get("/settings/password")
        .with_cookies_from(&response)
        .await
        .assert_ok();
    let user = User::find(user.id).await?.expect("the user");
    assert!(laravel::hash::check("new-password", &user.password).await);

    Ok(())
}

/// PHP doesn't use `AuthenticateSession`, so the other devices' sessions go on; their remember
/// cookies hold the old password's hash, so `SessionGuard` refuses them.
#[laravel::test]
async fn changing_the_password_keeps_the_other_sessions_and_ends_their_remember_cookies(
    app: Application,
) -> laravel::Result<()> {
    let user = User::factory().without_two_factor().create().await?;
    let other_device = app
        .post("/login")
        .form([
            ("email", user.email.as_str()),
            ("password", "password"),
            ("remember", "on"),
        ])
        .await;
    let remembered = other_device.cookie("remember_web").expect("a remember cookie");

    app.get("/settings/password")
        .cookie("remember_web", &remembered)
        .await
        .assert_ok();

    app.put("/settings/password")
        .acting_as(&user)
        .form([
            ("current_password", "wrong-password"),
            ("password", "new-password"),
            ("password_confirmation", "new-password"),
        ])
        .await
        .assert_session_has("errors.default.current_password", json!(["The password is incorrect."]));
    app.put("/settings/password")
        .acting_as(&user)
        .form([
            ("current_password", "password"),
            ("password", "new-password"),
            ("password_confirmation", "new-password"),
        ])
        .await
        .assert_redirect();

    app.get("/settings/password")
        .with_cookies_from(&other_device)
        .await
        .assert_ok();
    app.get("/settings/password")
        .cookie("remember_web", &remembered)
        .await
        .assert_redirect();

    Ok(())
}
