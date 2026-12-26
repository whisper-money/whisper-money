use app::models::User;
use laravel::model::update;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::json;

fn app_without_registration() -> Application {
    app::testing::configure()
        .with_env("REGISTRATION_ENABLED", "false")
        .create()
}

fn app_without_email_verification() -> Application {
    app::testing::configure()
        .with_env("EMAIL_VERIFICATION_ENABLED", "false")
        .create()
}

fn app_with_latam_pricing() -> Application {
    app::testing::configure()
        .with_env("SUBSCRIPTION_LATAM_PRICING", "true")
        .create()
}

fn app_with_the_demo_off() -> Application {
    app::testing::configure().with_env("DEMO_ENABLED", "false").create()
}

fn sign_up_form(email: &str) -> Vec<(&'static str, String)> {
    vec![
        ("name", "Test User".to_owned()),
        ("email", email.to_owned()),
        ("password", "password".to_owned()),
        ("password_confirmation", "password".to_owned()),
    ]
}

async fn registered(email: &str) -> laravel::Result<User> {
    Ok(User::first_where(User::email.eq(email))
        .await?
        .expect("the user signed up"))
}

#[laravel::test]
async fn the_login_page_renders_with_fortifys_props(app: Application) {
    app.get("/login")
        .await
        .assert_ok()
        .assert_inertia()
        .component("auth/login")
        .equals("canResetPassword", true)
        .equals("canRegister", true)
        .equals("status", json!(null));
}

#[laravel::test(app = app_without_registration)]
async fn the_login_page_hides_the_sign_up_link_while_sign_ups_are_off(app: Application) {
    app.get("/login").await.assert_inertia().equals("canRegister", false);
}

#[laravel::test]
async fn users_sign_in_and_are_remembered_as_returning(app: Application) -> laravel::Result<()> {
    let user = User::factory().without_two_factor().create().await?;

    app.post("/login")
        .form([("email", user.email.to_uppercase().as_str()), ("password", "password")])
        .await
        .assert_redirect_to("http://localhost/dashboard")
        .assert_cookie("whisper_money_returning_user", "1")
        .assert_authenticated_as(&user);

    let user = User::find(user.id).await?.expect("the user exists");
    assert!(user.last_logged_in_at.is_some());

    Ok(())
}

/// PHP's `SessionGuard::user()` dispatches `Login` when the cookie signs the user in, but not when
/// the session does.
#[laravel::test]
async fn coming_back_with_the_remember_cookie_counts_as_signing_in(app: Application) -> laravel::Result<()> {
    let user = User::factory().without_two_factor().create().await?;
    let signed_in = app
        .post("/login")
        .form([
            ("email", user.email.as_str()),
            ("password", "password"),
            ("remember", "on"),
        ])
        .await;
    let remembered = signed_in.cookie("remember_web").expect("the cookie");

    forget_last_login(&user).await?;
    let came_back = app.get("/settings/password").cookie("remember_web", &remembered).await;
    came_back.assert_ok().assert_authenticated_as(&user);
    assert!(last_login(&user).await?.is_some());

    forget_last_login(&user).await?;
    app.get("/settings/password")
        .with_cookies_from(&came_back)
        .await
        .assert_ok();
    assert!(last_login(&user).await?.is_none());

    Ok(())
}

#[laravel::test]
async fn a_deleted_users_remember_cookie_signs_nobody_in(app: Application) -> laravel::Result<()> {
    let user = User::factory().without_two_factor().create().await?;
    let signed_in = app
        .post("/login")
        .form([
            ("email", user.email.as_str()),
            ("password", "password"),
            ("remember", "on"),
        ])
        .await;
    let remembered = signed_in.cookie("remember_web").expect("the cookie");

    forget_last_login(&user).await?;
    update!(User::query().filter(User::id.eq(user.id)) { deleted_at: Some(laravel::now().timestamp()) }).await?;
    app.get("/settings/password")
        .cookie("remember_web", &remembered)
        .await
        .assert_guest();
    assert!(last_login(&user).await?.is_none());

    Ok(())
}

async fn forget_last_login(user: &User) -> laravel::Result<()> {
    update!(User::query().filter(User::id.eq(user.id)) { last_logged_in_at: None }).await?;

    Ok(())
}

async fn last_login(user: &User) -> laravel::Result<Option<Timestamp>> {
    Ok(User::find(user.id).await?.expect("the user").last_logged_in_at)
}

#[laravel::test]
async fn signing_in_goes_back_to_the_page_a_guest_was_turned_away_from(app: Application) -> laravel::Result<()> {
    let user = User::factory().without_two_factor().create().await?;

    app.post("/login")
        .with_session(json!({ "url": { "intended": "http://localhost/settings/profile" } }))
        .form([("email", user.email.as_str()), ("password", "password")])
        .await
        .assert_redirect_to("http://localhost/settings/profile");

    Ok(())
}

#[laravel::test]
async fn a_json_sign_in_answers_whether_it_needs_the_second_factor(app: Application) -> laravel::Result<()> {
    let user = User::factory().without_two_factor().create().await?;

    app.post("/login")
        .json(json!({ "email": user.email, "password": "password" }))
        .await
        .assert_ok()
        .assert_json(json!({ "two_factor": false }));

    Ok(())
}

#[laravel::test]
async fn a_wrong_password_is_refused(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    app.post("/login")
        .form([("email", user.email.as_str()), ("password", "wrong-password")])
        .await
        .assert_redirect()
        .assert_session_has(
            "errors.default.email",
            json!(["These credentials do not match our records."]),
        )
        .assert_guest();

    Ok(())
}

#[laravel::test]
async fn the_refusal_is_in_the_visitors_language(app: Application) {
    app.post("/login")
        .header("accept-language", "es-ES,es;q=0.9")
        .form([("email", "nobody@example.com"), ("password", "wrong-password")])
        .await
        .assert_session_has(
            "errors.default.email",
            json!(["Estas credenciales no coinciden con nuestros registros."]),
        );
}

#[laravel::test]
async fn deleted_users_can_not_sign_in(app: Application) -> laravel::Result<()> {
    User::factory()
        .without_two_factor()
        .create()
        .email("gone@example.com")
        .deleted_at(laravel::now().timestamp())
        .await?;

    app.post("/login")
        .form([("email", "gone@example.com"), ("password", "password")])
        .await
        .assert_invalid(&["email"])
        .assert_guest();

    Ok(())
}

#[laravel::test(app = app_with_the_demo_off)]
async fn the_demo_account_can_not_sign_in_while_the_demo_is_off(app: Application) -> laravel::Result<()> {
    User::factory()
        .without_two_factor()
        .create()
        .email("demo@whisper.money")
        .await?;

    app.post("/login")
        .form([("email", "demo@whisper.money"), ("password", "password")])
        .await
        .assert_invalid(&["email"])
        .assert_guest();

    Ok(())
}

#[laravel::test]
async fn a_user_with_two_factor_on_is_sent_to_the_challenge(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    app.post("/login")
        .form([
            ("email", user.email.as_str()),
            ("password", "password"),
            ("remember", "on"),
        ])
        .await
        .assert_redirect_to("http://localhost/two-factor-challenge")
        .assert_session_has("login.id", json!(user.id))
        .assert_session_has("login.remember", true)
        .assert_cookie_missing("whisper_money_returning_user")
        .assert_guest();

    app.post("/login")
        .json(json!({ "email": user.email, "password": "password" }))
        .await
        .assert_json(json!({ "two_factor": true }));

    Ok(())
}

#[laravel::test]
async fn sign_ins_are_throttled_per_email_and_ip(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    for _ in 0..5 {
        app.post("/login")
            .form([("email", user.email.as_str()), ("password", "wrong-password")])
            .await
            .assert_redirect();
    }

    app.post("/login")
        .form([("email", user.email.as_str()), ("password", "wrong-password")])
        .await
        .assert_status(429);

    app.post("/login")
        .form([("email", "someone-else@example.com"), ("password", "wrong-password")])
        .await
        .assert_redirect();

    Ok(())
}

#[laravel::test]
async fn signed_in_users_are_kept_off_the_guest_pages(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    for page in ["/login", "/register"] {
        app.get(page)
            .acting_as(&user)
            .await
            .assert_redirect_to("http://localhost/dashboard");
    }

    Ok(())
}

#[laravel::test]
async fn users_sign_out(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    app.post("/logout")
        .acting_as(&user)
        .await
        .assert_redirect_to("http://localhost/")
        .assert_guest();

    app.post("/logout")
        .acting_as(&user)
        .header("accept", "application/json")
        .await
        .assert_no_content();

    Ok(())
}

#[laravel::test]
async fn a_guest_is_sent_to_sign_up_or_to_sign_in_once_they_have(app: Application) {
    app.post("/logout")
        .header("accept", "application/json")
        .await
        .assert_status(401)
        .assert_json(json!({ "message": "Unauthenticated." }));

    app.post("/logout")
        .await
        .assert_redirect_to("http://localhost/register");

    app.post("/logout")
        .cookie("whisper_money_returning_user", "1")
        .await
        .assert_redirect_to("http://localhost/login");
}

#[laravel::test]
async fn a_guest_turned_away_from_a_form_comes_back_to_the_page_it_was_on(app: Application) {
    app.post("/logout")
        .header("referer", "http://localhost/settings/profile")
        .await
        .assert_redirect()
        .assert_session_has("url.intended", "http://localhost/settings/profile");

    app.post("/logout")
        .header("referer", "https://evil.example/phish")
        .await
        .assert_session_missing("url.intended");
}

#[laravel::test]
async fn the_sign_up_page_knows_which_pricing_card_sent_the_visitor(app: Application) {
    app.get("/register?plan=free")
        .await
        .assert_ok()
        .assert_inertia()
        .component("auth/register")
        .equals("signupPlan", "free");

    app.get("/register?plan=gold")
        .await
        .assert_inertia()
        .equals("signupPlan", json!(null));
}

#[laravel::test(app = app_without_registration)]
async fn sign_ups_are_forbidden_while_they_are_off(app: Application) -> laravel::Result<()> {
    app.get("/register").await.assert_forbidden();
    app.post("/register")
        .form(sign_up_form("test@example.com"))
        .await
        .assert_forbidden();

    assert!(User::first_where(User::email.eq("test@example.com")).await?.is_none());

    Ok(())
}

#[laravel::test]
async fn new_users_sign_up_into_onboarding(app: Application) -> laravel::Result<()> {
    let response = app
        .post("/register")
        .header("accept-language", "es-MX,es;q=0.9")
        .form(
            [
                sign_up_form("Test@Example.com"),
                vec![
                    ("timezone", "America/Mexico_City".to_owned()),
                    ("signup_plan", "free".to_owned()),
                ],
            ]
            .concat(),
        )
        .await;

    let user = registered("test@example.com").await?;
    response
        .assert_redirect_to("http://localhost/onboarding")
        .assert_cookie("whisper_money_returning_user", "1")
        .assert_authenticated_as(&user);

    assert_eq!(user.locale.as_deref(), Some("es"));
    assert_eq!(user.format_locale.as_deref(), Some("es-MX"));
    assert_eq!(user.currency_code, "MXN");
    assert_eq!(user.timezone.as_deref(), Some("America/Mexico_City"));
    assert_eq!(user.signup_plan.as_deref(), Some("free"));
    assert!(user.paywall_seen_at.is_some());
    assert!(user.email_verified_at.is_none());
    assert_eq!(user.price_arm, None);
    assert!(user.last_logged_in_at.is_some());

    Ok(())
}

#[laravel::test]
async fn an_unknown_timezone_is_dropped_and_the_known_one_picks_the_currency(app: Application) -> laravel::Result<()> {
    app.post("/register")
        .header("accept-language", "en-US,en;q=0.9")
        .form(
            [
                sign_up_form("india@example.com"),
                vec![("timezone", "Asia/Calcutta".to_owned())],
            ]
            .concat(),
        )
        .await
        .assert_redirect();
    app.post("/register")
        .header("accept-language", "en-US,en;q=0.9")
        .form(
            [
                sign_up_form("nowhere@example.com"),
                vec![("timezone", "Not/AZone".to_owned())],
            ]
            .concat(),
        )
        .await
        .assert_redirect();

    let india = registered("india@example.com").await?;
    assert_eq!(india.currency_code, "INR");
    assert_eq!(india.timezone.as_deref(), Some("Asia/Calcutta"));

    let nowhere = registered("nowhere@example.com").await?;
    assert_eq!(nowhere.currency_code, "USD");
    assert_eq!(nowhere.timezone, None);

    Ok(())
}

#[laravel::test(app = app_with_latam_pricing)]
async fn new_users_from_latin_america_get_the_latam_price(app: Application) -> laravel::Result<()> {
    app.post("/register")
        .form(
            [
                sign_up_form("bogota@example.com"),
                vec![("timezone", "America/Bogota".to_owned())],
            ]
            .concat(),
        )
        .await
        .assert_redirect();
    app.post("/register")
        .form(
            [
                sign_up_form("toronto@example.com"),
                vec![("timezone", "America/Toronto".to_owned())],
            ]
            .concat(),
        )
        .await
        .assert_redirect();

    assert_eq!(
        registered("bogota@example.com").await?.price_arm.as_deref(),
        Some("latam")
    );
    assert_eq!(registered("toronto@example.com").await?.price_arm, None);

    Ok(())
}

#[laravel::test(app = app_without_email_verification)]
async fn new_users_start_verified_while_verification_is_off(app: Application) -> laravel::Result<()> {
    app.post("/register")
        .form(sign_up_form("test@example.com"))
        .await
        .assert_redirect();

    assert!(registered("test@example.com").await?.email_verified_at.is_some());

    Ok(())
}

#[laravel::test]
async fn the_sign_up_form_is_validated(app: Application) -> laravel::Result<()> {
    User::factory().create().email("taken@example.com").await?;

    app.post("/register")
        .form([
            ("name", ""),
            ("email", "taken@example.com"),
            ("password", "short"),
            ("password_confirmation", "other"),
        ])
        .await
        .assert_invalid(&["name", "email", "password"])
        .assert_guest();

    Ok(())
}

#[laravel::test]
async fn a_post_without_its_csrf_token_is_a_419_as_in_php(app: Application) {
    app.post("/login")
        .header("sec-fetch-site", "cross-site")
        .header("accept", "application/json")
        .await
        .assert_status(419)
        .assert_json(json!({ "message": "CSRF token mismatch." }));

    app.post("/login")
        .header("sec-fetch-site", "cross-site")
        .header("x-inertia", "true")
        .await
        .assert_status(419);
}
