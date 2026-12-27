//! A trial about to end against PHP: what `fixtures/trial-by-php.php` had random users do over several
//! days (open the app with the banner, close it, open and take the two more weeks from the email), done
//! again here from the same rows with Stripe giving the same answers, comparing each response, what the
//! session is left holding, the exact requests sent to Stripe and the rows afterwards. Stripe is never
//! reached.

use app::models::User;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Map, Value, json};

use crate::support::provider_replay::{compared, page_of, rows};
use crate::support::replay;
use crate::support::stripe_replay::{seen, stripe_answering};

const FIXTURE: &str = include_str!("fixtures/trial-by-php.json");

/// What the extension page is about, and the banner every page shares.
const OWN_PROPS: [&str; 4] = ["extension", "canKeepPlan", "planIsOn", "trialEndingBanner"];

fn configured(enabled: &'static str) -> Application {
    app::testing::configure()
        .with_env("SUBSCRIPTIONS_ENABLED", enabled)
        .with_env("APP_URL", "http://localhost")
        .with_env("DEMO_EMAIL", "demo@example.com")
        .with_env("STRIPE_KEY", "pk_test_cross_check")
        .with_env("STRIPE_SECRET", "sk_test_cross_check")
        .with_env("STRIPE_API_BASE", "https://api.stripe.com")
        .create()
}

fn with_subscriptions() -> Application {
    configured("true")
}

fn without_subscriptions() -> Application {
    configured("false")
}

fn page(html: &str) -> Option<Value> {
    let page = page_of(html)?;
    let props: Map<String, Value> = page["props"]
        .as_object()?
        .iter()
        .filter(|(name, _)| OWN_PROPS.contains(&name.as_str()))
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect();

    Some(json!({ "component": page["component"], "props": props }))
}

/// The rows the steps write, as the fixture's `$effects` reads them.
async fn effects(user: &str) -> laravel::Result<Value> {
    let time = |column: &str| format!("'{column}', DATE_FORMAT({column}, '%Y-%m-%d %H:%i:%s')");
    let users = rows(format!(
        "SELECT CAST(JSON_ARRAYAGG(JSON_OBJECT('trial_banner_dismissed_for', trial_banner_dismissed_for, {})) AS CHAR) FROM users WHERE id = '{user}'",
        time("trial_extended_at"),
    ))
    .await?;
    let subscriptions = rows(format!(
        "SELECT CAST(COALESCE(JSON_ARRAYAGG(JSON_OBJECT('id', id, 'stripe_status', stripe_status, {}, {})), JSON_ARRAY()) AS CHAR) FROM subscriptions WHERE user_id = '{user}'",
        time("trial_ends_at"),
        time("ends_at"),
    ))
    .await?;

    Ok(json!({ "user": users[0], "subscriptions": subscriptions }))
}

/// The fields a refused input is about.
fn fields(errors: &Value) -> Value {
    json!(errors.as_object().expect("errors").keys().collect::<Vec<_>>())
}

async fn replay_group(app: &Application, index: usize) -> laravel::Result<()> {
    let fixture: Value = serde_json::from_str(FIXTURE)?;
    let mut mismatches = Vec::new();
    let (mut steps, mut requests, mut banners) = (0, 0, 0);

    for (number, scenario) in fixture["groups"][index]["scenarios"]
        .as_array()
        .expect("scenarios")
        .iter()
        .enumerate()
    {
        laravel::cache::flush().await?;
        replay(&json!([
            "DELETE FROM cache",
            "DELETE FROM transactions",
            "DELETE FROM accounts",
            "DELETE FROM categories",
            "DELETE FROM banks",
            "DELETE FROM subscriptions",
            "DELETE FROM users"
        ]))
        .await?;
        replay(&scenario["sql"]).await?;
        let user_id = scenario["user"].as_str().expect("a user");

        for (step_number, step) in scenario["steps"].as_array().expect("steps").iter().enumerate() {
            steps += 1;
            app.travel_to(step["now"].as_str().expect("a time").parse::<Timestamp>()?);
            let (uri, sent_as) = (
                step["uri"].as_str().expect("a URI"),
                step["as"].as_str().expect("a client"),
            );
            let label = format!("scenario {number}, step {step_number} ({uri} as {sent_as})");
            let user = User::query()
                .filter(User::id.eq(user_id.parse::<laravel::str::Uuid>()?))
                .first()
                .await?
                .expect("the user");
            let stripe = stripe_answering(&step["sent"]);

            let request = if step["method"] == "GET" {
                app.get(uri)
            } else {
                let request = app.post(uri).json(&step["input"]);
                if sent_as == "inertia" {
                    request.header("X-Inertia", "true")
                } else {
                    request
                }
            };
            let response = request
                .header(
                    "Accept",
                    if sent_as == "json" {
                        "application/json"
                    } else {
                        "text/html"
                    },
                )
                .from("http://localhost/settings/appearance")
                .acting_as(&user)
                .await;

            let mut answer = json!({ "status": response.status().as_u16() });
            if let Some(location) = response.header("location") {
                answer["location"] = json!(location);
                answer["success"] = response.session("success").cloned().unwrap_or(Value::Null);
                answer["errors"] = response
                    .session("errors")
                    .map_or(Value::Null, |errors| errors["default"].clone());
                if answer["errors"].get("dismissal_key").is_some() {
                    answer["errors"] = fields(&answer["errors"]);
                }
            } else if response.status() == 422 {
                answer["errors"] = fields(&serde_json::from_str::<Value>(&response.text())?["errors"]);
            } else if let Some(page) = page(&response.text()) {
                banners += usize::from(!page["props"]["trialEndingBanner"].is_null());
                answer["page"] = page;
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
        "group {index}: {steps} steps, {banners} banners, {requests} requests to Stripe, {} mismatches",
        mismatches.len()
    );
    assert!(
        mismatches.is_empty(),
        "{}",
        mismatches.iter().take(40).cloned().collect::<Vec<_>>().join("\n")
    );

    Ok(())
}

#[laravel::test(app = with_subscriptions)]
async fn a_trial_about_to_end_does_what_php_does(app: Application) -> laravel::Result<()> {
    replay_group(&app, 0).await
}

#[laravel::test(app = without_subscriptions)]
async fn a_trial_without_subscriptions_does_what_php_does(app: Application) -> laravel::Result<()> {
    replay_group(&app, 1).await
}
