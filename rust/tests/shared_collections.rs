//! The lists every page shares (`HandleInertiaRequests::userCollectionProps`), ported from
//! `tests/Feature/SharedCollectionPropsTest.php` and the bank connection cases of
//! `InertiaSharedDataTest.php`.

use app::enums::{AccountType, BankingProvider};
use app::models::{Account, AutomationRule, BankingConnection, Category, Label, User};
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::time::{Timestamp, ToSpan};
use serde_json::{Map, Value};

const COLLECTIONS: [&str; 5] = ["accounts", "categories", "banks", "automationRules", "labels"];

/// The page as the client gets it after an Inertia visit holding the given once-prop keys.
async fn visit(app: &Application, user: &User, held: &[String]) -> Value {
    let response = app
        .get("/privacy")
        .acting_as(user)
        .header("x-inertia", "true")
        .header("x-inertia-except-once-props", held.join(","))
        .await;
    response.assert_ok();

    response.json()
}

/// The once-prop key of each shared collection, in `COLLECTIONS` order.
fn collection_keys(page: &Value) -> Vec<String> {
    let once: Map<String, Value> = page["onceProps"].as_object().cloned().unwrap_or_default();

    COLLECTIONS
        .iter()
        .filter_map(|prop| {
            once.iter()
                .find(|(_, meta)| meta["prop"] == *prop)
                .map(|(key, _)| key.clone())
        })
        .collect()
}

fn sent(page: &Value) -> Vec<&'static str> {
    COLLECTIONS
        .into_iter()
        .filter(|prop| page["props"].get(*prop).is_some())
        .collect()
}

struct Setup {
    user: User,
    category: Category,
    label: Label,
    keys: Vec<String>,
}

/// A user with one of each list, the keys a first visit gave them, and the clock a second on, the
/// way a person's next click lands.
async fn setup(app: &Application) -> laravel::Result<Setup> {
    app.travel_to("2026-03-10T12:00:00Z".parse::<Timestamp>()?);
    let user = User::factory().onboarded().create().await?;
    create!(Account::factory() { user_id: user.id, r#type: AccountType::Checking }).await?;
    let category = create!(Category::factory() { user_id: user.id }).await?;
    let label = create!(Label::factory() { user_id: user.id }).await?;
    create!(AutomationRule::factory() { user_id: user.id }).await?;

    let keys = collection_keys(&visit(app, &user, &[]).await);
    app.travel_to("2026-03-10T12:00:01Z".parse::<Timestamp>()?);

    Ok(Setup {
        user,
        category,
        label,
        keys,
    })
}

#[laravel::test]
async fn the_first_visit_sends_every_collection_with_a_versioned_key(app: Application) -> laravel::Result<()> {
    let Setup {
        user, category, keys, ..
    } = setup(&app).await?;
    let page = visit(&app, &user, &[]).await;

    assert_eq!(sent(&page), COLLECTIONS);
    assert_eq!(keys.len(), 5);
    assert!(keys[1].starts_with(&format!("categories:{}:", user.id)), "{keys:?}");
    assert_eq!(page["props"]["categories"][0]["id"], category.id.to_string());
    assert!(page["onceProps"][&keys[0]]["expiresAt"].is_number());

    Ok(())
}

#[laravel::test]
async fn a_visit_holding_the_current_keys_skips_every_collection(app: Application) -> laravel::Result<()> {
    let Setup { user, keys, .. } = setup(&app).await?;
    let page = visit(&app, &user, &keys).await;

    assert!(sent(&page).is_empty());
    assert_eq!(collection_keys(&page), keys);

    Ok(())
}

#[laravel::test]
async fn the_keys_belong_to_one_user(app: Application) -> laravel::Result<()> {
    let Setup { keys, .. } = setup(&app).await?;
    let other = User::factory().onboarded().create().await?;
    let page = visit(&app, &other, &keys).await;

    assert_ne!(collection_keys(&page), keys);
    assert_eq!(sent(&page), COLLECTIONS);

    Ok(())
}

#[laravel::test]
async fn a_partial_reload_of_a_held_collection_sends_it_anyway(app: Application) -> laravel::Result<()> {
    let Setup {
        user, category, keys, ..
    } = setup(&app).await?;

    app.get("/privacy")
        .acting_as(&user)
        .header("x-inertia", "true")
        .header("x-inertia-partial-component", "privacy")
        .header("x-inertia-partial-data", "categories")
        .header("x-inertia-except-once-props", keys.join(","))
        .await
        .assert_ok()
        .assert_inertia()
        .equals("categories.0.id", category.id.to_string());

    Ok(())
}

#[laravel::test]
async fn each_write_resends_exactly_the_lists_it_shows_up_in(app: Application) -> laravel::Result<()> {
    let Setup {
        user,
        mut category,
        mut label,
        keys,
    } = setup(&app).await?;

    update!(category { name: "Renamed" }).await?;
    assert_eq!(
        sent(&visit(&app, &user, &keys).await),
        ["categories", "automationRules"]
    );

    let keys = collection_keys(&visit(&app, &user, &[]).await);
    app.travel_to("2026-03-10T12:00:02Z".parse::<Timestamp>()?);
    update!(label { name: "Renamed" }).await?;
    assert_eq!(sent(&visit(&app, &user, &keys).await), ["automationRules", "labels"]);

    let keys = collection_keys(&visit(&app, &user, &[]).await);
    app.travel_to("2026-03-10T12:00:03Z".parse::<Timestamp>()?);
    create!(Account::factory() { user_id: user.id }).await?;
    assert_eq!(sent(&visit(&app, &user, &keys).await), ["accounts"]);

    let keys = collection_keys(&visit(&app, &user, &[]).await);
    create!(app::models::Bank::factory() { user_id: user.id }).await?;
    assert_eq!(sent(&visit(&app, &user, &keys).await), ["banks"]);

    Ok(())
}

#[laravel::test]
async fn another_user_writing_leaves_the_keys_alone(app: Application) -> laravel::Result<()> {
    let Setup { user, keys, .. } = setup(&app).await?;
    let other = User::factory().create().await?;
    create!(Category::factory() { user_id: other.id }).await?;
    create!(Label::factory() { user_id: other.id }).await?;
    create!(Account::factory() { user_id: other.id }).await?;

    assert!(sent(&visit(&app, &user, &keys).await).is_empty());

    Ok(())
}

#[laravel::test]
async fn guests_get_empty_lists(app: Application) {
    let page = app.get("/privacy").header("x-inertia", "true").await.json();

    for prop in COLLECTIONS
        .into_iter()
        .chain(["bankingConnections", "bankConnectionIssues"])
    {
        assert_eq!(page["props"][prop], serde_json::json!([]), "{prop}");
    }
}

#[laravel::test]
async fn bank_connection_issues_list_expired_and_stuck_connections_with_a_way_to_reconnect(
    app: Application,
) -> laravel::Result<()> {
    let user = User::factory().onboarded().create().await?;
    let consent_lapsed = create!(BankingConnection::factory() {
        user_id: user.id,
        aspsp_name: "Santander",
        valid_until: Some(laravel::now().timestamp() - 24.hours()),
    })
    .await?;
    let flagged_expired =
        create!(BankingConnection::factory().expired() { user_id: user.id, aspsp_name: "BBVA" }).await?;
    let out_of_retries = create!(BankingConnection::factory().error() {
        user_id: user.id,
        aspsp_name: "ING",
        valid_until: Some(laravel::now().timestamp() + 720.hours()),
        consecutive_sync_failures: 4,
    })
    .await?;
    let api_key_failed = create!(BankingConnection::factory().api_key_provider(BankingProvider::Kraken).error() {
        user_id: user.id,
        consecutive_sync_failures: 3,
    })
    .await?;
    // Healthy, still retrying, and another user's: none of them asks for a reconnect.
    create!(BankingConnection::factory() { user_id: user.id, valid_until: Some(laravel::now().timestamp() + 24.hours()) }).await?;
    create!(BankingConnection::factory().error() { user_id: user.id, consecutive_sync_failures: 2 }).await?;
    BankingConnection::factory().expired().create().await?;

    let reconnect = |connection: &BankingConnection| {
        format!("http://localhost/open-banking/connections/{}/reconnect", connection.id)
    };

    app.get("/privacy")
        .acting_as(&user)
        .await
        .assert_inertia()
        .has_count("bankConnectionIssues", 4)
        .equals("bankConnectionIssues.0.id", flagged_expired.id.to_string())
        .equals("bankConnectionIssues.0.reason", "expired")
        .equals("bankConnectionIssues.1.id", out_of_retries.id.to_string())
        .equals("bankConnectionIssues.1.reason", "error")
        .equals("bankConnectionIssues.1.reconnect_url", reconnect(&out_of_retries))
        .equals("bankConnectionIssues.2.id", api_key_failed.id.to_string())
        .equals("bankConnectionIssues.2.provider", "kraken")
        .equals("bankConnectionIssues.2.reconnect_url", Value::Null)
        .equals("bankConnectionIssues.3.id", consent_lapsed.id.to_string())
        .equals("bankConnectionIssues.3.reason", "expired")
        .equals("bankConnectionIssues.3.reconnect_url", reconnect(&consent_lapsed));

    Ok(())
}
