//! The two-factor challenge that finishes a login (`/two-factor-challenge`), and the TOTP codes it
//! checks, which must be the ones PHP's Google2FA computes.

use app::events::{
    RecoveryCodeReplaced, TwoFactorAuthenticationChallenged, TwoFactorAuthenticationFailed,
    ValidTwoFactorAuthenticationCodeProvided,
};
use app::models::User;
use app::support::crypt::{decrypt_serialized_with, encrypt_serialized};
use app::totp::totp;
use laravel::crypt::{Cipher, Encrypter};
use laravel::event;
use laravel::model::update;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::json;

const SECRET: &str = "JBSWY3DPEHPK3PXP";
const RECOVERY_CODES: [&str; 2] = ["abcDEF1234-XYZxyz5678", "Qwerty0987-Asdfgh6543"];

/// The time the tests run at, so the codes below are known: Unix second 1,700,000,000.
const NOW: i64 = 1_700_000_000;

/// `encrypt(json_encode(RECOVERY_CODES))`, as Fortify stores `users.two_factor_recovery_codes`,
/// written by PHP 8.5 with the test key of `tests/encryption.rs`.
const PHP_ENCRYPTED_RECOVERY_CODES: &str = "eyJpdiI6ImthNGMwc29KQlJhVkZKeVZ2enJQUWc9PSIsInZhbHVlIjoieG1NSGhsZndLUXJIMm9GR2RGV1VZTUVQRDFoU04rb1RSM2g4Tlc5cjd2Rk9WRzU1VnQ3TisxditGRjg5NG5CeWx4aWVjVHJrWUxBU0pPalJGL1RJYlE9PSIsIm1hYyI6ImQ0ZDFhNjgyYzE1NzU4NjRlMTUxODk5ZjRjYmU5NzA3ZTU0YmM1N2IzZjBlMGEzNDFlMWUxMGI4ODg2YjQ0NjQiLCJ0YWciOiIifQ==";

/// The code of `SECRET` `steps` steps of 30 seconds from [`NOW`].
fn code(steps: i64) -> String {
    totp(SECRET, NOW / 30 + steps).expect("the secret is valid base32")
}

/// A user with two-factor confirmed, waiting at the challenge after giving their password.
async fn challenged_user(app: &Application) -> laravel::Result<User> {
    app.travel_to(Timestamp::from_second(NOW)?);

    let mut user = User::factory().without_two_factor().create().await?;
    update!(user {
        two_factor_secret: Some(encrypt_serialized(SECRET)?),
        two_factor_recovery_codes: Some(encrypt_serialized(&json!(RECOVERY_CODES).to_string())?),
        two_factor_confirmed_at: Some(laravel::now().timestamp()),
    })
    .await?;

    Ok(user)
}

fn waiting_at_the_challenge(user: &User) -> serde_json::Value {
    json!({ "login": { "id": user.id, "remember": true } })
}

#[test]
fn codes_match_the_ones_php_computes_for_a_php_encrypted_secret() {
    let encrypter = Encrypter::new("base64:d2hpc3Blci1tb25leS1wYXJpdHktdGVzdC1rZXktMzI=", Cipher::Aes256Cbc).unwrap();
    // `encrypt('JBSWY3DPEHPK3PXP')`, as in `tests/encryption.rs`.
    let secret = decrypt_serialized_with(
        &encrypter,
        "eyJpdiI6IldUbFkwNTZtWnY4dVUzR09tOWxOVUE9PSIsInZhbHVlIjoiOUdGR3dWbnR3cDdnajcyUk9jN1pzeDFBMUdQY09UdU1ERXhsYXo1YmR1OD0iLCJtYWMiOiIyMjYyMTUxMDAwY2QzNTQ1Njc3YTZjM2Y4YmE2ZDIwNzMxYWY0Mjc4OGViNzZhODk1ZDdhNjc5MWUyZThhYWNlIiwidGFnIjoiIn0=",
    )
    .unwrap();

    // `(new Google2FA)->oathTotp($secret, intdiv($time, 30))` for each time, with PHP 8.5.
    assert_eq!(totp(&secret, 1_700_000_000 / 30).unwrap(), "324550");
    assert_eq!(totp(&secret, 1_234_567_890 / 30).unwrap(), "742275");
    assert_eq!(totp(&secret, 59 / 30).unwrap(), "996554");

    let codes = decrypt_serialized_with(&encrypter, PHP_ENCRYPTED_RECOVERY_CODES).unwrap();
    assert_eq!(serde_json::from_str::<Vec<String>>(&codes).unwrap(), RECOVERY_CODES);
}

#[test]
fn the_qr_code_url_is_the_one_google2fa_builds() {
    // `(new Google2FA)->getQRCodeUrl('Whisper Money', 'ana+2fa@example.com', 'JBSWY3DPEHPK3PXP')`.
    assert_eq!(
        app::totp::qr_code_url("Whisper Money", "ana+2fa@example.com", SECRET),
        "otpauth://totp/Whisper%20Money:ana%2B2fa%40example.com?secret=JBSWY3DPEHPK3PXP&issuer=Whisper%20Money&algorithm=SHA1&digits=6&period=30"
    );
}

#[laravel::test]
async fn the_login_announces_the_challenge(app: Application) -> laravel::Result<()> {
    let events = event::fake();
    let user = challenged_user(&app).await?;

    app.post("/login")
        .form([("email", user.email.as_str()), ("password", "password")])
        .await
        .assert_redirect_to("http://localhost/two-factor-challenge");

    events.assert_dispatched_where::<TwoFactorAuthenticationChallenged>(|event| event.user.id == user.id);

    Ok(())
}

#[laravel::test]
async fn the_challenge_page_is_for_a_login_waiting_on_its_second_factor(app: Application) -> laravel::Result<()> {
    let user = challenged_user(&app).await?;

    app.get("/two-factor-challenge")
        .with_session(waiting_at_the_challenge(&user))
        .await
        .assert_ok()
        .assert_inertia()
        .component("auth/two-factor-challenge");

    app.get("/two-factor-challenge")
        .await
        .assert_redirect_to("http://localhost/login");

    app.get("/two-factor-challenge")
        .acting_as(&user)
        .await
        .assert_redirect_to("http://localhost/dashboard");

    Ok(())
}

#[laravel::test]
async fn a_code_of_the_current_or_a_neighbouring_step_signs_in(app: Application) -> laravel::Result<()> {
    let user = challenged_user(&app).await?;

    for steps in [-1, 0, 1] {
        let events = event::fake();

        app.post("/two-factor-challenge")
            .with_session(waiting_at_the_challenge(&user))
            .form([("code", code(steps))])
            .await
            .assert_redirect_to("http://localhost/dashboard")
            .assert_session_missing("login.id")
            .assert_cookie_present("whisper_money_returning_user")
            .assert_authenticated_as(&user);

        events.assert_dispatched_where::<ValidTwoFactorAuthenticationCodeProvided>(|event| event.user.id == user.id);
    }

    Ok(())
}

#[laravel::test]
async fn a_code_two_steps_away_is_refused(app: Application) -> laravel::Result<()> {
    let user = challenged_user(&app).await?;

    for steps in [-2, 2] {
        app.post("/two-factor-challenge")
            .with_session(waiting_at_the_challenge(&user))
            .form([("code", code(steps))])
            .await
            .assert_redirect_to("http://localhost/two-factor-challenge")
            .assert_guest();
    }

    Ok(())
}

#[laravel::test]
async fn a_code_signs_in_only_once(app: Application) -> laravel::Result<()> {
    let user = challenged_user(&app).await?;

    app.post("/two-factor-challenge")
        .with_session(waiting_at_the_challenge(&user))
        .json(json!({ "code": code(0) }))
        .await
        .assert_no_content();

    app.post("/two-factor-challenge")
        .with_session(waiting_at_the_challenge(&user))
        .json(json!({ "code": code(0) }))
        .await
        .assert_unprocessable()
        .assert_json_path(
            "errors.code.0",
            "The provided two factor authentication code was invalid.",
        );

    Ok(())
}

#[laravel::test]
async fn a_recovery_code_signs_in_and_is_replaced(app: Application) -> laravel::Result<()> {
    let events = event::fake();
    let user = challenged_user(&app).await?;

    app.post("/two-factor-challenge")
        .with_session(waiting_at_the_challenge(&user))
        .form([("recovery_code", RECOVERY_CODES[1])])
        .await
        .assert_redirect_to("http://localhost/dashboard")
        .assert_authenticated_as(&user);

    let user = User::find(user.id).await?.expect("the user exists");
    let codes = app::actions::two_factor::recovery_codes(&user)?;
    assert_eq!(codes.len(), 2);
    assert_eq!(codes[0], RECOVERY_CODES[0]);
    assert_ne!(codes[1], RECOVERY_CODES[1]);
    assert!(codes[1].len() == 21 && codes[1].as_bytes()[10] == b'-');
    events.assert_dispatched_where::<RecoveryCodeReplaced>(|event| event.code == RECOVERY_CODES[1]);

    Ok(())
}

#[laravel::test]
async fn a_wrong_code_keeps_the_challenge_open(app: Application) -> laravel::Result<()> {
    let events = event::fake();
    let user = challenged_user(&app).await?;

    app.post("/two-factor-challenge")
        .with_session(waiting_at_the_challenge(&user))
        .from("/two-factor-challenge")
        .form([("code", "000000")])
        .await
        .assert_redirect_to("http://localhost/two-factor-challenge")
        .assert_invalid(&["code"])
        .assert_session_has("login.id", json!(user.id))
        .assert_guest();

    app.post("/two-factor-challenge")
        .with_session(waiting_at_the_challenge(&user))
        .json(json!({ "recovery_code": "not-a-code" }))
        .await
        .assert_unprocessable()
        .assert_json_path(
            "errors.recovery_code.0",
            "The provided two factor recovery code was invalid.",
        );

    events.assert_dispatched_times::<TwoFactorAuthenticationFailed>(2);

    Ok(())
}

#[laravel::test]
async fn without_a_login_waiting_the_challenge_fails(app: Application) -> laravel::Result<()> {
    challenged_user(&app).await?;

    app.post("/two-factor-challenge")
        .json(json!({ "code": code(0) }))
        .await
        .assert_unprocessable()
        .assert_json_path(
            "errors.code.0",
            "The provided two factor authentication code was invalid.",
        );

    Ok(())
}

#[laravel::test]
async fn challenge_attempts_are_throttled_per_login(app: Application) -> laravel::Result<()> {
    let user = challenged_user(&app).await?;

    for _ in 0..5 {
        app.post("/two-factor-challenge")
            .with_session(waiting_at_the_challenge(&user))
            .json(json!({ "code": "000000" }))
            .await
            .assert_unprocessable();
    }

    app.post("/two-factor-challenge")
        .with_session(waiting_at_the_challenge(&user))
        .json(json!({ "code": code(0) }))
        .await
        .assert_status(429);

    let mut other = User::factory().without_two_factor().create().await?;
    update!(other {
        two_factor_secret: Some(encrypt_serialized(SECRET)?),
        two_factor_confirmed_at: Some(laravel::now().timestamp()),
    })
    .await?;
    app.post("/two-factor-challenge")
        .with_session(waiting_at_the_challenge(&other))
        .json(json!({ "code": code(1) }))
        .await
        .assert_no_content();

    Ok(())
}

#[laravel::test]
async fn a_code_that_isnt_a_string_is_invalid_input(app: Application) -> laravel::Result<()> {
    let user = challenged_user(&app).await?;

    for code in [json!(123_456), json!(["123456"])] {
        app.post("/two-factor-challenge")
            .with_session(waiting_at_the_challenge(&user))
            .json(json!({ "code": code }))
            .await
            .assert_unprocessable()
            .assert_invalid(&["code"]);
    }

    Ok(())
}
