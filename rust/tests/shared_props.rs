//! The props every page shares and the `web` middleware around them, ported from the PHP app's
//! `tests/Feature/InertiaSharedDataTest.php` and `WelcomeLanguageTest.php` onto the pages Rust
//! serves.

use app::enums::{AccountType, TransactionSource};
use app::models::{Account, Transaction, User};
use laravel::db;
use laravel::model::create;
use laravel::str::Uuid;
use laravel::testing::prelude::*;

#[laravel::test]
async fn a_guest_gets_the_props_php_shares_with_every_page(app: Application) {
    app.get("/privacy")
        .header("accept-language", "es-MX,es;q=0.9")
        .await
        .assert_ok()
        .assert_inertia()
        .component("privacy")
        .equals("auth.user", json!(null))
        .equals("auth.hasProPlan", false)
        .equals("auth.isAdmin", false)
        .equals("flash.success", json!(null))
        .equals("subscriptionsEnabled", false)
        .equals("demoCredentials", json!(null))
        .equals("sidebarOpen", true)
        .equals("chartColorScheme", "colorful")
        .equals("features.cashflow", true)
        .equals("features.forecast", false)
        .equals("notifications", json!(null))
        .equals("achievements", json!(null))
        .equals("accounts", json!([]))
        .equals("bankingConnections", json!([]))
        .equals("showHeaderAddTransaction", false)
        .equals("locale", "es-MX")
        .equals("pricing.defaultPlan", "yearly")
        .equals("pricing.currency", "EUR")
        .equals("pricing.plans.yearly.price", 53.94)
        .equals("pricing.secondOfferDiscount", json!({ "percentOff": 30, "months": 3 }))
        .missing("pricing.latam")
        .equals("currencies.decimals.JPY", 0)
        .equals(
            "currencies.profile.0",
            json!({ "code": "USD", "name": "Dólar estadounidense" }),
        )
        .has_count("formatLocales", 43)
        .satisfies(
            "translations",
            |translations: serde_json::Map<String, serde_json::Value>| translations.len() > 1000,
        );
}

#[laravel::test]
async fn the_translations_are_a_once_prop_keyed_by_language_and_file(app: Application) {
    let response = app
        .get("/terms")
        .header("x-inertia", "true")
        .header("accept-language", "fr-FR")
        .await;

    let once = &response.json()["onceProps"];
    assert!(
        once.as_object()
            .and_then(|props| props.keys().find(|key| key.starts_with("translations:fr:")))
            .is_some(),
        "{once}"
    );
    assert_eq!(
        once["showHeaderAddTransaction:guest"]["prop"],
        "showHeaderAddTransaction"
    );
}

#[laravel::test]
async fn a_lang_query_translates_the_page_and_is_remembered(app: Application) {
    let response = app.get("/privacy?lang=fr").header("accept-language", "en-US").await;
    response
        .assert_ok()
        .assert_see(r#"<html lang="fr""#)
        .assert_inertia()
        .equals("locale", "en-US")
        .equals("currencies.profile.0.name", "dollar américain");

    app.get("/privacy")
        .with_cookies_from(&response)
        .await
        .assert_see(r#"<html lang="fr""#);
}

#[laravel::test]
async fn the_demo_login_is_prefilled_on_request(app: Application) {
    app.get("/privacy?demo=1").await.assert_inertia().equals(
        "demoCredentials",
        json!({ "email": "demo@whisper.money", "password": "demo" }),
    );
}

#[laravel::test]
async fn the_sidebar_and_appearance_follow_their_cookies(app: Application) {
    app.get("/privacy")
        .cookie("sidebar_state", "false")
        .cookie("appearance", "dark")
        .await
        .assert_see(r#"class="notranslate dark""#)
        .assert_see(r##"<meta name="theme-color" content="#1c1c1c">"##)
        .assert_inertia()
        .equals("sidebarOpen", false);
}

#[laravel::test]
async fn a_user_is_shared_as_php_serializes_them(app: Application) -> laravel::Result<()> {
    let user = insert_user("reader@example.com").await?;
    let (id, user_id) = (laravel::str::uuid(), user.id);
    db::query!(
        "INSERT INTO user_settings (id, user_id, chart_color_scheme, include_loans_in_net_worth_chart)
        VALUES ({id}, {user_id}, 'neutral', 1)"
    )
    .insert()
    .await?;

    app.get("/privacy")
        .acting_as(&user)
        .header("accept-language", "fr-CA")
        .await
        .assert_ok()
        .assert_inertia()
        .equals("auth.user.email", "reader@example.com")
        .equals("auth.user.created_at", "2026-01-02T03:04:05.000000Z")
        .missing("auth.user.password")
        .missing("auth.user.remember_token")
        .missing("auth.user.price_arm")
        .equals("auth.hasProPlan", true)
        .equals("auth.isDemoAccount", false)
        .equals("chartColorScheme", "neutral")
        .equals("includeLoansInNetWorthChart", true)
        .equals("includeRealEstateInNetWorthChart", false)
        .equals("achievements", json!({ "unlocked": 0, "total": 59 }))
        .equals("locale", "fr-CA")
        .equals("auth.user.locale", "fr")
        .equals("auth.user.format_locale", "fr-CA");

    let user = User::find(user.id).await?.expect("the user exists");
    assert_eq!(user.locale.as_deref(), Some("fr"));
    assert_eq!(user.format_locale.as_deref(), Some("fr-CA"));

    Ok(())
}

#[laravel::test]
async fn a_visit_on_the_next_day_carries_the_streak_forward(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-03-10T12:00:00Z".parse::<laravel::time::Timestamp>()?);
    let user = insert_user("streak@example.com").await?;
    let id = user.id;
    db::query!(
        "UPDATE users SET last_active_at = '2026-03-09 12:00:00', visit_streak = 3, longest_visit_streak = 3,
        visit_week_streak = 2, longest_visit_week_streak = 5 WHERE id = {id}"
    )
    .update()
    .await?;
    let user = User::find(user.id).await?.expect("the user exists");

    app.get("/privacy")
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("auth.user.visit_streak", 4)
        .equals("auth.user.longest_visit_streak", 4)
        .equals("auth.user.visit_week_streak", 2)
        .equals("auth.user.longest_visit_week_streak", 5)
        .equals("auth.user.last_active_at", "2026-03-10T12:00:00.000000Z");

    let days: u64 = db::table("user_active_days")
        .filter(db::col("user_id").eq(user.id))
        .count()
        .await?;
    assert_eq!(days, 1);

    Ok(())
}

#[laravel::test]
async fn the_streak_turns_on_the_day_of_a_utc_offset_php_accepts(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-03-10T22:30:00Z".parse::<laravel::time::Timestamp>()?);
    let user = insert_user("offset@example.com").await?;
    let id = user.id;
    db::query!(
        "UPDATE users SET timezone = '+02:00', last_active_at = '2026-03-10 08:00:00', visit_streak = 1,
        longest_visit_streak = 1 WHERE id = {id}"
    )
    .update()
    .await?;
    let user = User::find(user.id).await?.expect("the user exists");

    // 00:30 on the 11th at +02:00, still the 10th in UTC.
    app.get("/privacy")
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("auth.user.visit_streak", 2);

    Ok(())
}

#[laravel::test]
async fn a_second_visit_within_minutes_writes_nothing(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-03-10T12:00:00Z".parse::<laravel::time::Timestamp>()?);
    let user = insert_user("throttled@example.com").await?;
    let id = user.id;
    db::query!("UPDATE users SET last_active_at = '2026-03-10 11:58:00', visit_streak = 2 WHERE id = {id}")
        .update()
        .await?;
    let user = User::find(user.id).await?.expect("the user exists");

    app.get("/privacy")
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("auth.user.last_active_at", "2026-03-10T11:58:00.000000Z")
        .equals("auth.user.visit_streak", 2);

    Ok(())
}

#[laravel::test]
async fn a_hand_entry_user_gets_the_header_button_and_their_live_connections(app: Application) -> laravel::Result<()> {
    let user = insert_user("ledger@example.com").await?;
    let user_id = user.id;
    let (account_id, live, deleted) = (laravel::str::uuid(), laravel::str::uuid(), laravel::str::uuid());
    db::query!("UPDATE users SET onboarded_at = NOW() WHERE id = {user_id}")
        .update()
        .await?;
    db::query!(
        "INSERT INTO accounts (id, user_id, name, currency_code, type, created_at, updated_at)
        VALUES ({account_id}, {user_id}, 'Wallet', 'EUR', 'checking', NOW(), NOW())"
    )
    .insert()
    .await?;
    for source in ["manually_created", "imported", "imported"] {
        let id = laravel::str::uuid();
        db::query!(
            "INSERT INTO transactions (id, user_id, account_id, description, transaction_date, amount, currency_code, source, created_at, updated_at)
            VALUES ({id}, {user_id}, {account_id}, 'Coffee', CURDATE(), -250, 'EUR', {source}, NOW(), NOW())"
        )
        .insert()
        .await?;
    }
    db::query!(
        "INSERT INTO banking_connections (id, user_id, provider, aspsp_name, aspsp_country, status, created_at, updated_at, deleted_at)
        VALUES ({live}, {user_id}, 'enablebanking', 'Live Bank', 'ES', 'active', NOW(), NOW(), NULL),
            ({deleted}, {user_id}, 'enablebanking', 'Gone Bank', 'ES', 'active', NOW(), NOW(), NOW())"
    )
    .insert()
    .await?;
    let user = User::find(user_id).await?.expect("the user exists");

    app.get("/privacy")
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("showHeaderAddTransaction", true)
        .equals(
            "bankingConnections",
            json!([{ "id": live, "aspsp_name": "Live Bank", "provider": "enablebanking", "status": "active" }]),
        );

    Ok(())
}

/// `HeaderAddTransactionTest`: what counts as adding by hand, by how many transactions the reader
/// typed or imported and how many days ago.
#[laravel::test]
async fn the_header_button_needs_a_quarter_of_the_last_month_typed_by_hand(app: Application) -> laravel::Result<()> {
    const TYPED: TransactionSource = TransactionSource::ManuallyCreated;
    const IMPORTED: TransactionSource = TransactionSource::Imported;

    for (case, transactions, shown) in [
        (
            "a big old import, then typed",
            &[(120, IMPORTED, 44), (27, TYPED, 35), (34, TYPED, 5)][..],
            true,
        ),
        ("a mostly imported month", &[(40, IMPORTED, 3), (5, TYPED, 3)], false),
        ("exactly a quarter", &[(3, IMPORTED, 3), (1, TYPED, 3)], true),
        ("nothing in the last month", &[(10, TYPED, 45)], false),
    ] {
        let (user, account) = ledger_owner().await?;
        for (count, source, days_ago) in transactions {
            transactions_days_ago(&account, *count, *source, *days_ago).await?;
        }

        assert_eq!(header_button(&app, &user).await, shown, "{case}");
    }

    Ok(())
}

#[laravel::test]
async fn deleted_transactions_and_other_readers_do_not_count_for_the_header_button(
    app: Application,
) -> laravel::Result<()> {
    let (user, account) = ledger_owner().await?;
    transactions_days_ago(&account, 3, TransactionSource::Imported, 3).await?;
    let (other, others_account) = ledger_owner().await?;
    transactions_days_ago(&others_account, 5, TransactionSource::ManuallyCreated, 3).await?;
    assert!(!header_button(&app, &user).await);
    assert!(header_button(&app, &other).await);

    for typed in transactions_days_ago(&account, 2, TransactionSource::ManuallyCreated, 3).await? {
        typed.delete().await?;
    }
    assert!(!header_button(&app, &user).await);

    Ok(())
}

async fn ledger_owner() -> laravel::Result<(User, Account)> {
    let user = User::factory().onboarded().create().await?;
    let account = create!(Account::factory() { user_id: user.id, r#type: AccountType::Checking }).await?;

    Ok((user, account))
}

async fn transactions_days_ago(
    account: &Account,
    count: usize,
    source: TransactionSource,
    days: i64,
) -> laravel::Result<Vec<Transaction>> {
    let mut transactions = Vec::with_capacity(count);
    for _ in 0..count {
        let transaction = create!(Transaction::factory() {
            source,
            user_id: account.user_id,
            account_id: account.id,
            category_id: None,
            created_at: laravel::now().timestamp() - (24 * days).hours(),
        })
        .await?;
        transactions.push(transaction);
    }

    Ok(transactions)
}

async fn header_button(app: &Application, user: &User) -> bool {
    let page = app.get("/privacy").acting_as(user).await.assert_inertia();

    page.prop("showHeaderAddTransaction") == Some(&json!(true))
}

#[laravel::test]
async fn a_missing_page_is_the_not_found_error(app: Application) {
    app.get("/no-such-page").await.assert_not_found();
}

async fn insert_user(email: &str) -> laravel::Result<User> {
    let id: Uuid = laravel::str::uuid();
    db::query!(
        "INSERT INTO users (id, name, email, password, created_at, updated_at)
        VALUES ({id}, 'Reader', {email}, 'not-a-hash', '2026-01-02 03:04:05', '2026-01-02 03:04:05')"
    )
    .insert()
    .await?;

    Ok(User::find(id).await?.expect("the user was just inserted"))
}

fn app_with_a_built_manifest() -> Application {
    let fixture = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/asset-version");

    app::testing::configure().with_env("APP_BASE_PATH", fixture).create()
}

fn app_without_a_build() -> Application {
    let fixture = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures");

    app::testing::configure().with_env("APP_BASE_PATH", fixture).create()
}

fn app_with_an_asset_url() -> Application {
    app::testing::configure()
        .with_env("ASSET_URL", "https://cdn.example.com")
        .create()
}

/// The asset version is the one PHP's Inertia middleware gives for the same build, so that a
/// client's `X-Inertia-Version` from either backend matches the other's. The expected hashes are
/// PHP's `hash('xxh128', …)` and `hash_file('xxh128', …)`.
#[laravel::test(app = app_with_a_built_manifest)]
async fn the_asset_version_hashes_the_vite_manifest_as_php_does(app: Application) {
    // An Inertia visit: the fixture has no root view, and a stale version would answer `409`.
    app.get("/privacy")
        .header("x-inertia", "true")
        .header("x-inertia-version", "7f7d8de7262585a7b744f23733495563")
        .await
        .assert_ok()
        .assert_inertia()
        .version("7f7d8de7262585a7b744f23733495563");
}

#[laravel::test(app = app_with_an_asset_url)]
async fn the_asset_version_hashes_the_asset_url_when_set(app: Application) {
    app.get("/privacy")
        .await
        .assert_ok()
        .assert_inertia()
        .version("dc213476a33179c7653461de39933c44");
}

#[laravel::test(app = app_without_a_build)]
async fn the_asset_version_is_empty_without_a_build(app: Application) {
    app.get("/privacy")
        .header("x-inertia", "true")
        .await
        .assert_ok()
        .assert_inertia()
        .version("");
}
