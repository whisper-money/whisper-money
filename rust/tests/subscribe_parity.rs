//! The pages under `/subscribe` against PHP: what `fixtures/subscribe-by-php.php` had random users
//! do, done again here from the same rows with Stripe giving the same answers, comparing each
//! response, what the session is left holding, the exact requests sent to Stripe and the rows
//! afterwards. Stripe is never reached.

use std::collections::BTreeMap;

use app::models::User;
use laravel::http::client as http;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Map, Value, json};

use crate::support::provider_replay::{compared, page_of, rows};
use crate::support::replay;

const FIXTURE: &str = include_str!("fixtures/subscribe-by-php.json");

/// What each page is about, and what every page shares of the plan.
const OWN_PROPS: &[&str] = &[
    "stats",
    "canUseFreePlan",
    "canEscapeToFreePlan",
    "canManageConnectionsForFreePlan",
    "pause",
    "banks",
    "transactionsCount",
    "hasAiConsent",
    "gate",
    "continueUrl",
    "showSecondOffer",
    "secondOfferBacklog",
    "subscriptionsEnabled",
];

/// An app with one of the fixture's `$groups` of settings.
fn configured(settings: [(&'static str, &'static str); 6]) -> Application {
    app::testing::configure()
        .with_envs(settings)
        .with_env("APP_URL", "http://localhost")
        .with_env("DEMO_EMAIL", "demo@example.com")
        .with_env("STRIPE_SECRET", "sk_test_cross_check")
        .with_env("STRIPE_API_BASE", "https://api.stripe.com")
        .create()
}

fn with_everything_on() -> Application {
    configured([
        ("SUBSCRIPTIONS_ENABLED", "true"),
        ("SUBSCRIPTION_LATAM_PRICING", "true"),
        ("SUBSCRIPTION_SECOND_OFFER", "true"),
        ("SUBSCRIPTIONS_DEFAULT_PLAN", "yearly"),
        ("STRIPE_SECOND_OFFER_COUPON_ID", "wm_offer"),
        ("STRIPE_TAX_RATES", "txr_1,txr_2"),
    ])
}

fn without_latam() -> Application {
    configured([
        ("SUBSCRIPTIONS_ENABLED", "true"),
        ("SUBSCRIPTION_LATAM_PRICING", "false"),
        ("SUBSCRIPTION_SECOND_OFFER", "true"),
        ("SUBSCRIPTIONS_DEFAULT_PLAN", "monthly"),
        ("STRIPE_SECOND_OFFER_COUPON_ID", "wm_offer"),
        ("STRIPE_TAX_RATES", "txr_1"),
    ])
}

/// The framework reads an empty variable as unset; a blank one stands in for what production clears.
fn without_second_offer() -> Application {
    configured([
        ("SUBSCRIPTIONS_ENABLED", "true"),
        ("SUBSCRIPTION_LATAM_PRICING", "true"),
        ("SUBSCRIPTION_SECOND_OFFER", "false"),
        ("SUBSCRIPTIONS_DEFAULT_PLAN", "yearly"),
        ("STRIPE_SECOND_OFFER_COUPON_ID", " "),
        ("STRIPE_TAX_RATES", " "),
    ])
}

fn without_subscriptions() -> Application {
    configured([
        ("SUBSCRIPTIONS_ENABLED", "false"),
        ("SUBSCRIPTION_LATAM_PRICING", "false"),
        ("SUBSCRIPTION_SECOND_OFFER", "true"),
        ("SUBSCRIPTIONS_DEFAULT_PLAN", "yearly"),
        ("STRIPE_SECOND_OFFER_COUPON_ID", "wm_offer"),
        ("STRIPE_TAX_RATES", "txr_1"),
    ])
}

/// Stripe giving the answers PHP got, in order.
fn stripe_answering(sent: &Value) -> http::HttpFake {
    let mut answers = http::sequence();
    for request in sent.as_array().expect("requests") {
        let status = u16::try_from(request["answer"]["status"].as_u64().expect("a status")).expect("a status");
        answers = answers.push(http::response().status(status).json(request["answer"]["json"].clone()));
    }

    http::fake().with("*", answers.when_empty(http::response().status(418).json(json!({}))))
}

/// A request as the fixture records it. A write PHP sends once carries no idempotency key here.
fn seen(request: &http::Request) -> Value {
    let url = url::Url::parse(request.url()).expect("a URL");
    let params: BTreeMap<String, String> = if request.method().as_str() == "POST" {
        url::form_urlencoded::parse(request.body()).into_owned().collect()
    } else {
        url.query_pairs().into_owned().collect()
    };

    json!({
        "method": request.method().as_str(),
        "path": url.path(),
        "params": params,
        "authorization": request.header("Authorization"),
        "version": request.header("Stripe-Version"),
        "retries": if request.header("Idempotency-Key").is_some() { 1 } else { 0 },
    })
}

fn page(html: &str) -> Option<Value> {
    let page = page_of(html)?;
    let props: Map<String, Value> = page["props"]
        .as_object()?
        .iter()
        .filter(|(name, _)| OWN_PROPS.contains(&name.as_str()))
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect();
    let mut auth = page["props"]["auth"].clone();
    auth.as_object_mut()?.shift_remove("user");
    let issues: Vec<Value> = page["props"]["bankConnectionIssues"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|issue| json!({ "id": issue["id"], "reason": issue["reason"] }))
        .collect();

    Some(json!({ "component": page["component"], "props": props, "auth": auth, "issues": issues }))
}

/// The rows the steps write, as the fixture's `$effects` reads them.
async fn effects(user: &str) -> laravel::Result<Value> {
    let time = |column: &str| format!("'{column}', DATE_FORMAT({column}, '%Y-%m-%d %H:%i:%s')");
    let read = async |table: &str, order: &str, fields: String| -> laravel::Result<Vec<Value>> {
        let ordered = format!("(SELECT * FROM {table} = '{user}' ORDER BY {order} LIMIT 1000) found");
        rows(format!(
            "SELECT CAST(COALESCE(JSON_ARRAYAGG(JSON_OBJECT({fields})), JSON_ARRAY()) AS CHAR) FROM {ordered}"
        ))
        .await
    };

    let users = read(
        "users WHERE id",
        "id",
        format!(
            "'stripe_id', stripe_id, {}, {}",
            time("paywall_seen_at"),
            time("second_offer_shown_at")
        ),
    )
    .await?;

    Ok(json!({
        "user": users[0],
        "consents": read(
            "ai_consents WHERE user_id",
            "accepted_at, version, revoked_at",
            format!("'scope', scope, 'version', version, {}, {}", time("accepted_at"), time("revoked_at")),
        )
        .await?,
        "connections": read(
            "banking_connections WHERE user_id",
            "id",
            format!("'id', id, 'status', status, {}", time("deleted_at")),
        )
        .await?,
        "accounts": read(
            "accounts WHERE user_id",
            "id",
            format!("'id', id, 'banking_connection_id', banking_connection_id, {}", time("deleted_at")),
        )
        .await?,
        "answers": read(
            "free_plan_survey_responses WHERE user_id",
            "reason, details, gate",
            format!("'reason', reason, 'details', details, 'gate', gate, {}", time("converted_at")),
        )
        .await?,
    }))
}

async fn replay_group(app: &Application, index: usize) -> laravel::Result<()> {
    let fixture: Value = serde_json::from_str(FIXTURE)?;
    app.travel_to("2026-12-01T10:00:00Z".parse::<Timestamp>()?);
    let mut mismatches = Vec::new();
    let (mut steps, mut requests) = (0, 0);

    for (number, scenario) in fixture["groups"][index]["scenarios"]
        .as_array()
        .expect("scenarios")
        .iter()
        .enumerate()
    {
        laravel::cache::flush().await?;
        // The fixture's autoincrement ids start over in each scenario, and one user is the demo.
        replay(&json!([
            "DELETE FROM cache",
            "DELETE FROM subscriptions",
            "DELETE FROM ai_consents",
            "DELETE FROM user_leads",
            "DELETE FROM users"
        ]))
        .await?;
        replay(&scenario["sql"]).await?;
        let user_id = scenario["user"].as_str().expect("a user");

        for (step_number, step) in scenario["steps"].as_array().expect("steps").iter().enumerate() {
            steps += 1;
            let (method, uri) = (
                step["method"].as_str().expect("a method"),
                step["uri"].as_str().expect("a URI"),
            );
            let label = format!("scenario {number}, step {step_number} ({method} {uri})");
            let user = User::query()
                .filter(User::id.eq(user_id.parse::<laravel::str::Uuid>()?))
                .first()
                .await?
                .expect("the user");
            let stripe = stripe_answering(&step["sent"]);

            let mut request = if method == "POST" {
                app.post(uri)
                    .header("Accept", "application/json")
                    .json(if step["body"].is_null() {
                        json!({})
                    } else {
                        step["body"].clone()
                    })
            } else {
                app.get(uri).header("Accept", "text/html")
            };
            if !step["return"].is_null() {
                request = request.with_session(json!({ "subscription": { "onboarding_return": step["return"] } }));
            }
            let response = request.acting_as(&user).await;

            let status = response.status().as_u16();
            let mut answer = json!({ "status": status });
            if let Some(location) = response.header("location") {
                answer["location"] = json!(location);
            } else if status == 422 {
                answer["errors"] = serde_json::from_str::<Value>(&response.text())?["errors"].clone();
            } else if let Some(page) = page(&response.text()) {
                answer["page"] = page;
            }
            if status < 500 {
                answer["return"] = response
                    .session("subscription.onboarding_return")
                    .cloned()
                    .unwrap_or(Value::Null);
            }
            compared(&label, &answer, &step["response"], &mut mismatches);

            let sent: Vec<Value> = stripe.sent().iter().map(seen).collect();
            requests += sent.len();
            let mut expected = step["sent"].clone();
            for request in expected.as_array_mut().expect("requests") {
                request.as_object_mut().expect("a request").shift_remove("answer");
            }
            compared(&format!("{label} sent"), &json!(sent), &expected, &mut mismatches);
            compared(
                &format!("{label} effects"),
                &effects(user_id).await?,
                &step["effects"],
                &mut mismatches,
            );
        }
    }

    eprintln!(
        "group {index}: {steps} steps, {requests} requests to Stripe, {} mismatches",
        mismatches.len()
    );
    assert!(
        mismatches.is_empty(),
        "{}",
        mismatches.iter().take(40).cloned().collect::<Vec<_>>().join("\n")
    );

    Ok(())
}

#[laravel::test(app = with_everything_on)]
async fn subscribing_does_what_php_does(app: Application) -> laravel::Result<()> {
    replay_group(&app, 0).await
}

#[laravel::test(app = without_latam)]
async fn subscribing_without_the_latam_price_does_what_php_does(app: Application) -> laravel::Result<()> {
    replay_group(&app, 1).await
}

#[laravel::test(app = without_second_offer)]
async fn subscribing_without_the_second_offer_does_what_php_does(app: Application) -> laravel::Result<()> {
    replay_group(&app, 2).await
}

#[laravel::test(app = without_subscriptions)]
async fn the_subscribe_pages_without_subscriptions_do_what_php_does(app: Application) -> laravel::Result<()> {
    replay_group(&app, 3).await
}
