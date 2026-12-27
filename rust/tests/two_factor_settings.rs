//! Turning two-factor on, confirming it and off from the settings page: Fortify's two-factor routes
//! under `/user/*` and the `settings/two-factor` page.

use app::actions::two_factor::{recovery_codes, secret};
use app::events::{
    RecoveryCodesGenerated, TwoFactorAuthenticationConfirmed, TwoFactorAuthenticationDisabled,
    TwoFactorAuthenticationEnabled,
};
use app::models::User;
use app::totp::totp;
use laravel::event;
use laravel::http::Method;
use laravel::model::update;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

const NOW: i64 = 1_700_000_000;

/// A session in which the password was just confirmed, as `password.confirm` asks.
fn password_confirmed() -> Value {
    json!({ "auth": { "password_confirmed_at": NOW } })
}

async fn user_without_two_factor(app: &Application) -> laravel::Result<User> {
    app.travel_to(Timestamp::from_second(NOW)?);

    User::factory().without_two_factor().create().await
}

async fn fresh(user: &User) -> laravel::Result<User> {
    Ok(User::find(user.id).await?.expect("the user exists"))
}

/// Enables two-factor for the user over HTTP and returns the pending secret.
async fn enable(app: &Application, user: &User) -> laravel::Result<String> {
    app.post("/user/two-factor-authentication")
        .acting_as(&fresh(user).await?)
        .with_session(password_confirmed())
        .json(json!({}))
        .await
        .assert_ok();

    Ok(secret(&fresh(user).await?)?.expect("two-factor was enabled"))
}

#[laravel::test]
async fn every_endpoint_asks_for_the_password_first(app: Application) -> laravel::Result<()> {
    let user = user_without_two_factor(&app).await?;
    let endpoints = [
        (Method::POST, "/user/two-factor-authentication"),
        (Method::DELETE, "/user/two-factor-authentication"),
        (Method::POST, "/user/confirmed-two-factor-authentication"),
        (Method::GET, "/user/two-factor-qr-code"),
        (Method::GET, "/user/two-factor-secret-key"),
        (Method::GET, "/user/two-factor-recovery-codes"),
        (Method::POST, "/user/two-factor-recovery-codes"),
        (Method::GET, "/settings/two-factor"),
    ];

    for (method, uri) in endpoints {
        app.request(method.clone(), uri)
            .acting_as(&fresh(&user).await?)
            .await
            .assert_redirect_to("http://localhost/user/confirm-password");

        app.request(method, uri)
            .acting_as(&fresh(&user).await?)
            .json(json!({}))
            .await
            .assert_status(423)
            .assert_json_path("message", "Password confirmation required.");
    }

    Ok(())
}

#[laravel::test]
async fn enabling_stores_a_pending_secret_and_eight_recovery_codes(app: Application) -> laravel::Result<()> {
    let events = event::fake();
    let user = user_without_two_factor(&app).await?;

    app.post("/user/two-factor-authentication")
        .acting_as(&fresh(&user).await?)
        .with_session(password_confirmed())
        .from("/settings/two-factor")
        .await
        .assert_redirect_to("http://localhost/settings/two-factor")
        .assert_session_has("status", "two-factor-authentication-enabled");

    let user = fresh(&user).await?;
    let secret = secret(&user)?.expect("a secret");
    let codes = recovery_codes(&user)?;
    assert_eq!(secret.len(), 16);
    assert!(
        secret
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || (b'2'..=b'7').contains(&byte))
    );
    assert_eq!(codes.len(), 8);
    assert!(codes.iter().all(|code| {
        let (left, right) = code.split_once('-').unwrap_or_default();
        left.len() == 10
            && right.len() == 10
            && (left.to_owned() + right)
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric())
    }));
    assert!(user.two_factor_confirmed_at.is_none());
    events.assert_dispatched::<TwoFactorAuthenticationEnabled>();

    Ok(())
}

#[laravel::test]
async fn enabling_again_keeps_the_secret_unless_forced(app: Application) -> laravel::Result<()> {
    let user = user_without_two_factor(&app).await?;
    let first = enable(&app, &user).await?;

    assert_eq!(enable(&app, &user).await?, first);

    app.post("/user/two-factor-authentication")
        .acting_as(&fresh(&user).await?)
        .with_session(password_confirmed())
        .json(json!({ "force": true }))
        .await
        .assert_ok();
    let second = secret(&fresh(&user).await?)?.expect("a secret");
    assert_ne!(second, first);

    app.post("/user/two-factor-authentication")
        .acting_as(&fresh(&user).await?)
        .with_session(password_confirmed())
        .form([("force", "1")])
        .await
        .assert_redirect();
    assert_ne!(secret(&fresh(&user).await?)?.as_deref(), Some(second.as_str()));

    Ok(())
}

#[laravel::test]
async fn the_qr_code_and_the_secret_are_shown_only_once_enabled(app: Application) -> laravel::Result<()> {
    let user = user_without_two_factor(&app).await?;

    app.get("/user/two-factor-qr-code")
        .acting_as(&fresh(&user).await?)
        .with_session(password_confirmed())
        .await
        .assert_exact_json(json!([]));
    app.get("/user/two-factor-secret-key")
        .acting_as(&fresh(&user).await?)
        .with_session(password_confirmed())
        .await
        .assert_not_found()
        .assert_json_path("message", "Two factor authentication has not been enabled.");

    let secret = enable(&app, &user).await?;

    let response = app
        .get("/user/two-factor-qr-code")
        .acting_as(&fresh(&user).await?)
        .with_session(password_confirmed())
        .await;
    let qr_code: Value = response.assert_ok().json();
    assert!(
        qr_code["svg"]
            .as_str()
            .is_some_and(|svg| svg.starts_with("<svg") && svg.contains(r#"width="192""#))
    );
    assert_eq!(
        qr_code["url"],
        app::totp::qr_code_url(&laravel::config().app.name, &user.email, &secret)
    );

    app.get("/user/two-factor-secret-key")
        .acting_as(&fresh(&user).await?)
        .with_session(password_confirmed())
        .await
        .assert_exact_json(json!({ "secretKey": secret }));

    Ok(())
}

#[laravel::test]
async fn a_valid_code_confirms_two_factor(app: Application) -> laravel::Result<()> {
    let events = event::fake();
    let user = user_without_two_factor(&app).await?;
    let secret = enable(&app, &user).await?;

    app.post("/user/confirmed-two-factor-authentication")
        .acting_as(&fresh(&user).await?)
        .with_session(password_confirmed())
        .from("/settings/two-factor")
        .form([("code", totp(&secret, NOW / 30)?)])
        .await
        .assert_redirect_to("http://localhost/settings/two-factor")
        .assert_session_has("status", "two-factor-authentication-confirmed");

    assert!(fresh(&user).await?.has_enabled_two_factor_authentication());
    events.assert_dispatched::<TwoFactorAuthenticationConfirmed>();

    Ok(())
}

#[laravel::test]
async fn a_code_sent_as_a_json_number_confirms_too(app: Application) -> laravel::Result<()> {
    let user = user_without_two_factor(&app).await?;
    let secret = enable(&app, &user).await?;
    // A code without a leading zero, so the number reads back as the same digits...
    let step = (NOW / 30..)
        .find(|&step| !totp(&secret, step).is_ok_and(|code| code.starts_with('0')))
        .unwrap_or_default();
    app.travel_to(Timestamp::from_second(step * 30)?);
    let code: u32 = totp(&secret, step)?.parse()?;

    app.post("/user/confirmed-two-factor-authentication")
        .acting_as(&fresh(&user).await?)
        .with_session(password_confirmed())
        .json(json!({ "code": code }))
        .await
        .assert_ok();

    assert!(fresh(&user).await?.two_factor_confirmed_at.is_some());

    Ok(())
}

#[laravel::test]
async fn a_wrong_code_is_an_error_of_the_confirmation_form(app: Application) -> laravel::Result<()> {
    let user = user_without_two_factor(&app).await?;
    enable(&app, &user).await?;

    app.post("/user/confirmed-two-factor-authentication")
        .acting_as(&fresh(&user).await?)
        .with_session(password_confirmed())
        .from("/settings/two-factor")
        .form([("code", "000000")])
        .await
        .assert_redirect_to("http://localhost/settings/two-factor")
        .assert_invalid_in("confirmTwoFactorAuthentication", &["code"])
        .assert_session_has("_old_input.code", "000000");

    app.post("/user/confirmed-two-factor-authentication")
        .acting_as(&fresh(&user).await?)
        .with_session(password_confirmed())
        .json(json!({}))
        .await
        .assert_unprocessable()
        .assert_json_path(
            "errors.code.0",
            "The provided two factor authentication code was invalid.",
        );

    assert!(fresh(&user).await?.two_factor_confirmed_at.is_none());

    Ok(())
}

#[laravel::test]
async fn the_recovery_codes_are_listed_and_regenerated(app: Application) -> laravel::Result<()> {
    let events = event::fake();
    let user = user_without_two_factor(&app).await?;

    app.get("/user/two-factor-recovery-codes")
        .acting_as(&fresh(&user).await?)
        .with_session(password_confirmed())
        .await
        .assert_exact_json(json!([]));

    enable(&app, &user).await?;
    let before = recovery_codes(&fresh(&user).await?)?;
    app.get("/user/two-factor-recovery-codes")
        .acting_as(&fresh(&user).await?)
        .with_session(password_confirmed())
        .await
        .assert_exact_json(json!(before));

    app.post("/user/two-factor-recovery-codes")
        .acting_as(&fresh(&user).await?)
        .with_session(password_confirmed())
        .from("/settings/two-factor")
        .await
        .assert_redirect_to("http://localhost/settings/two-factor")
        .assert_session_has("status", "recovery-codes-generated");

    let after = recovery_codes(&fresh(&user).await?)?;
    assert_eq!(after.len(), 8);
    assert!(after.iter().all(|code| !before.contains(code)));
    events.assert_dispatched::<RecoveryCodesGenerated>();

    Ok(())
}

#[laravel::test]
async fn disabling_forgets_the_secret_the_codes_and_the_confirmation(app: Application) -> laravel::Result<()> {
    let events = event::fake();
    let user = user_without_two_factor(&app).await?;
    let secret = enable(&app, &user).await?;
    app.post("/user/confirmed-two-factor-authentication")
        .acting_as(&fresh(&user).await?)
        .with_session(password_confirmed())
        .json(json!({ "code": totp(&secret, NOW / 30)? }))
        .await
        .assert_ok();

    app.delete("/user/two-factor-authentication")
        .acting_as(&fresh(&user).await?)
        .with_session(password_confirmed())
        .from("/settings/two-factor")
        .await
        .assert_redirect_to("http://localhost/settings/two-factor")
        .assert_session_has("status", "two-factor-authentication-disabled");

    let user = fresh(&user).await?;
    assert!(user.two_factor_secret.is_none() && user.two_factor_recovery_codes.is_none());
    assert!(user.two_factor_confirmed_at.is_none());
    events.assert_dispatched::<TwoFactorAuthenticationDisabled>();

    Ok(())
}

#[laravel::test]
async fn the_settings_page_shows_whether_two_factor_is_on(app: Application) -> laravel::Result<()> {
    let user = user_without_two_factor(&app).await?;

    app.get("/settings/two-factor")
        .acting_as(&fresh(&user).await?)
        .with_session(password_confirmed())
        .await
        .assert_ok()
        .assert_inertia()
        .component("settings/two-factor")
        .equals("twoFactorEnabled", false)
        .equals("requiresConfirmation", true);

    let confirmed = User::factory().create().await?;
    app.get("/settings/two-factor")
        .acting_as(&confirmed)
        .with_session(password_confirmed())
        .await
        .assert_inertia()
        .equals("twoFactorEnabled", true);

    Ok(())
}

/// Fortify's `ensureStateIsValid()`: the page right after enabling keeps the pending secret for
/// the user to confirm, a later visit turns it off, unless a wrong code is there to retry.
#[laravel::test]
async fn the_settings_page_turns_off_a_secret_left_unconfirmed(app: Application) -> laravel::Result<()> {
    let user = user_without_two_factor(&app).await?;
    let session = json!({ "auth": { "password_confirmed_at": NOW }, "two_factor_empty_at": NOW - 5 });
    enable(&app, &user).await?;

    let first_visit = app
        .get("/settings/two-factor")
        .acting_as(&fresh(&user).await?)
        .with_session(session.clone())
        .await;
    first_visit
        .assert_ok()
        .assert_session_has("two_factor_confirming_at", NOW);
    assert!(fresh(&user).await?.two_factor_secret.is_some());

    app.travel_to(Timestamp::from_second(NOW + 1)?);
    let mut retrying = session.clone();
    retrying["two_factor_confirming_at"] = json!(NOW);
    retrying["_old_input"] = json!({ "code": "000000" });
    app.get("/settings/two-factor")
        .acting_as(&fresh(&user).await?)
        .with_session(retrying.clone())
        .await
        .assert_ok();
    assert!(fresh(&user).await?.two_factor_secret.is_some());

    retrying.as_object_mut().map(|session| session.remove("_old_input"));
    app.get("/settings/two-factor")
        .acting_as(&fresh(&user).await?)
        .with_session(retrying)
        .await
        .assert_ok()
        .assert_session_missing("two_factor_confirming_at");
    assert!(fresh(&user).await?.two_factor_secret.is_none());

    Ok(())
}

/// A wrong code from the page leaves the pending secret in place for the next try, in any language.
#[laravel::test]
async fn a_wrong_code_can_be_retried_in_every_language(app: Application) -> laravel::Result<()> {
    for locale in ["en", "es", "fr"] {
        let mut user = user_without_two_factor(&app).await?;
        update!(user {
            locale: Some(locale.to_owned())
        })
        .await?;
        let pending = enable(&app, &user).await?;
        let mut session = password_confirmed();
        session["two_factor_empty_at"] = json!(NOW);
        session["two_factor_confirming_at"] = json!(NOW);

        app.travel_to(Timestamp::from_second(NOW + 5)?);
        app.post("/user/confirmed-two-factor-authentication")
            .acting_as(&fresh(&user).await?)
            .with_session(session)
            .from("http://localhost/settings/two-factor")
            .form([("code", "000000")])
            .await
            .assert_redirect_to("http://localhost/settings/two-factor")
            .assert_invalid_in("confirmTwoFactorAuthentication", &["code"])
            .assert_session_has("_old_input.code", "000000");
        assert_eq!(secret(&fresh(&user).await?)?, Some(pending), "{locale}");
    }

    Ok(())
}
