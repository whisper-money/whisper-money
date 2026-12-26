use app::models::User;
use app::notifications::ResetPassword;
use laravel::db::{self, values};
use laravel::hash;
use laravel::notification;
use laravel::testing::prelude::*;
use laravel::time::ToSpan;
use serde_json::json;

/// The token of the reset link the fake recorded last for `user`.
fn sent_token(notifications: &notification::NotificationFake) -> String {
    let sent = notifications.sent::<ResetPassword>();

    sent.last().expect("a reset link was sent").notification().token.clone()
}

async fn has_password(user: &User, password: &str) -> laravel::Result<bool> {
    let user = User::find(user.id).await?.expect("the user exists");

    Ok(hash::check(password, &user.password).await)
}

fn reset_form<'a>(token: &'a str, email: &'a str, password: &'a str) -> [(&'static str, &'a str); 4] {
    [
        ("token", token),
        ("email", email),
        ("password", password),
        ("password_confirmation", password),
    ]
}

#[laravel::test]
async fn the_forgot_password_page_renders(app: Application) {
    app.get("/forgot-password")
        .await
        .assert_ok()
        .assert_inertia()
        .component("auth/forgot-password")
        .equals("status", json!(null));
}

#[laravel::test]
async fn a_password_is_reset_with_the_emailed_link(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let notifications = notification::fake();

    app.post("/forgot-password")
        .header("Referer", "http://localhost/forgot-password")
        .form([("email", user.email.to_uppercase().as_str())])
        .await
        .assert_redirect_to("http://localhost/forgot-password")
        .assert_session_has("status", json!("We have emailed your password reset link."));

    let token = sent_token(&notifications);
    notifications.assert_sent_to_where::<ResetPassword>(&user, |sent| {
        sent.mail().is_some_and(|email| {
            email.subject() == "Reset your password"
                && email.text().is_some_and(|text| {
                    text.contains(&format!("http://localhost/reset-password/{token}?email="))
                        && text.contains("expire in 60 minutes")
                })
        })
    });

    app.post("/reset-password")
        .form(reset_form(&token, &user.email, "new-password"))
        .await
        .assert_redirect_to("http://localhost/login")
        .assert_session_has("status", json!("Your password has been reset."));

    assert!(has_password(&user, "new-password").await?);
    assert_eq!(db::table("password_reset_tokens").count().await?, 0);

    let user_after = User::find(user.id).await?.expect("the user exists");
    assert_ne!(user_after.remember_token, user.remember_token);

    Ok(())
}

#[laravel::test]
async fn a_token_php_stored_resets_the_password(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    // `DatabaseTokenRepository` stores `Hash::make($token)`: this is PHP's `password_hash()` of it.
    let token = "4f7c5b0d1e2a3c4b5a69788796a5b4c3d2e1f00112233445566778899aabbccd";
    let hashed = "$2y$04$WmWfRiBaAgLxCJ.Yyb2qh.oyGe7WK7oYcRlWyDqwYeFODcoC/.bWq";
    db::table("password_reset_tokens")
        .insert(values! { email: &user.email, token: hashed, created_at: laravel::now().timestamp() })
        .await?;

    app.post("/reset-password")
        .form(reset_form(token, &user.email, "new-password"))
        .await
        .assert_redirect_to("http://localhost/login");

    assert!(has_password(&user, "new-password").await?);

    Ok(())
}

#[laravel::test]
async fn an_expired_or_wrong_token_is_refused(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let notifications = notification::fake();

    app.post("/forgot-password")
        .form([("email", user.email.as_str())])
        .await;
    let token = sent_token(&notifications);

    app.post("/reset-password")
        .form(reset_form("not-the-token", &user.email, "new-password"))
        .await
        .assert_session_has("errors.default.email", json!(["This password reset token is invalid."]));

    app.travel(61.minutes());

    app.post("/reset-password")
        .json(json!({
            "token": token,
            "email": user.email,
            "password": "new-password",
            "password_confirmation": "new-password",
        }))
        .await
        .assert_status(422)
        .assert_json_path("errors.email", json!(["This password reset token is invalid."]));

    assert!(has_password(&user, "password").await?);

    Ok(())
}

#[laravel::test]
async fn the_new_password_is_checked_only_with_a_good_token(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let notifications = notification::fake();

    app.post("/forgot-password")
        .form([("email", user.email.as_str())])
        .await;
    let token = sent_token(&notifications);

    app.post("/reset-password")
        .form([
            ("token", token.as_str()),
            ("email", user.email.as_str()),
            ("password", "new-password"),
            ("password_confirmation", "another-password"),
        ])
        .await
        .assert_session_has(
            "errors.default.password",
            json!(["The password field confirmation does not match."]),
        );

    assert!(has_password(&user, "password").await?);

    Ok(())
}

#[laravel::test]
async fn an_unknown_address_or_a_second_link_within_the_minute_gets_an_error(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let notifications = notification::fake();

    app.post("/forgot-password")
        .form([("email", "nobody@example.com")])
        .await
        .assert_session_has(
            "errors.default.email",
            json!(["We can't find a user with that email address."]),
        );

    app.post("/forgot-password")
        .json(json!({ "email": user.email }))
        .await
        .assert_ok()
        .assert_json(json!({ "message": "We have emailed your password reset link." }));
    app.post("/forgot-password")
        .form([("email", user.email.as_str())])
        .await
        .assert_session_has("errors.default.email", json!(["Please wait before retrying."]));

    assert_eq!(notifications.sent::<ResetPassword>().len(), 1);

    Ok(())
}

#[laravel::test]
async fn the_reset_page_renders_the_token_and_the_email_of_the_link(app: Application) {
    app.get("/reset-password/abc?email=jane%40example.com")
        .await
        .assert_ok()
        .assert_inertia()
        .component("auth/reset-password")
        .equals("token", "abc")
        .equals("email", "jane@example.com");

    app.get("/reset-password/abc")
        .await
        .assert_inertia()
        .equals("email", json!(null));
}

#[laravel::test]
async fn the_reset_pages_are_for_guests(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    app.get("/forgot-password")
        .acting_as(&user)
        .await
        .assert_redirect_to("http://localhost/dashboard");

    Ok(())
}

#[laravel::test]
async fn the_right_password_is_confirmed(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    app.get("/user/confirm-password")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("auth/confirm-password");

    app.post("/user/confirm-password")
        .acting_as(&user)
        .with_session(json!({ "url": { "intended": "http://localhost/settings/two-factor" } }))
        .form([("password", "password")])
        .await
        .assert_redirect_to("http://localhost/settings/two-factor")
        .assert_session_present("auth.password_confirmed_at");

    app.post("/user/confirm-password")
        .acting_as(&user)
        .json(json!({ "password": "password" }))
        .await
        .assert_status(201);

    Ok(())
}

#[laravel::test]
async fn a_wrong_or_missing_password_is_refused(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    for form in [vec![("password", "not-the-password")], vec![]] {
        app.post("/user/confirm-password")
            .acting_as(&user)
            .form(form)
            .await
            .assert_session_has(
                "errors.default.password",
                json!(["The provided password was incorrect."]),
            )
            .assert_session_missing("auth.password_confirmed_at");
    }

    app.post("/user/confirm-password")
        .acting_as(&user)
        .json(json!({ "password": "not-the-password" }))
        .await
        .assert_status(422);

    Ok(())
}

#[laravel::test]
async fn the_confirmation_status_says_whether_and_when(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let ten_seconds_ago = laravel::now().timestamp().as_second() - 10;

    app.get("/user/confirmed-password-status")
        .acting_as(&user)
        .header("Accept", "application/json")
        .await
        .assert_ok()
        .assert_json(json!({ "confirmed": false }))
        .assert_header_missing("X-Retry-After");

    app.get("/user/confirmed-password-status")
        .acting_as(&user)
        .with_session(json!({ "auth": { "password_confirmed_at": ten_seconds_ago } }))
        .await
        .assert_json(json!({ "confirmed": true }))
        .assert_header_present("X-Retry-After");

    app.get("/user/confirmed-password-status?seconds=5")
        .acting_as(&user)
        .with_session(json!({ "auth": { "password_confirmed_at": ten_seconds_ago } }))
        .await
        .assert_json(json!({ "confirmed": false }));

    Ok(())
}

#[laravel::test(app = app::testing::with_guarded_pages)]
async fn the_password_confirm_middleware_asks_until_the_password_is_confirmed(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let now = laravel::now().timestamp().as_second();

    app.get("/_guarded/confirmed")
        .acting_as(&user)
        .await
        .assert_redirect_to("http://localhost/user/confirm-password")
        .assert_session_has("url.intended", json!("http://localhost/_guarded/confirmed"));
    app.get("/_guarded/confirmed")
        .acting_as(&user)
        .header("Accept", "application/json")
        .await
        .assert_status(423)
        .assert_json(json!({ "message": "Password confirmation required." }));
    app.get("/_guarded/confirmed")
        .acting_as(&user)
        .with_session(json!({ "auth": { "password_confirmed_at": now } }))
        .await
        .assert_ok();
    app.get("/_guarded/confirmed")
        .acting_as(&user)
        .with_session(json!({ "auth": { "password_confirmed_at": now - 10_801 } }))
        .await
        .assert_redirect_to("http://localhost/user/confirm-password");

    Ok(())
}
