//! The in-app cancel flow, "Resume now" and "Keep yearly" against PHP: what `fixtures/cancellation-by-php.php` had
//! random users do, done again here from the same rows with Stripe giving the same answers, comparing
//! each response, what the session is left holding, the exact requests sent to Stripe and the rows
//! afterwards. Stripe is never reached.

use app::models::User;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

use crate::support::provider_replay::{compared, rows};
use crate::support::replay;
use crate::support::stripe_replay::{seen, stripe_answering};

const FIXTURE: &str = include_str!("fixtures/cancellation-by-php.json");

fn configured(enabled: &'static str, coupon: &'static str) -> Application {
    app::testing::configure()
        .with_env("SUBSCRIPTIONS_ENABLED", enabled)
        .with_env("STRIPE_RETENTION_COUPON_ID", coupon)
        .with_env("APP_URL", "http://localhost")
        .with_env("DEMO_EMAIL", "demo@example.com")
        .with_env("STRIPE_KEY", "pk_test_cross_check")
        .with_env("STRIPE_SECRET", "sk_test_cross_check")
        .with_env("STRIPE_API_BASE", "https://api.stripe.com")
        .create()
}

fn with_a_coupon() -> Application {
    configured("true", "wm_retention_30_3m")
}

fn without_a_coupon() -> Application {
    configured("true", " ")
}

fn without_subscriptions() -> Application {
    configured("false", "wm_retention_30_3m")
}

/// The rows the steps write, as the fixture's `$effects` reads them.
async fn effects(user: &str) -> laravel::Result<Value> {
    let time = |column: &str| format!("'{column}', DATE_FORMAT({column}, '%Y-%m-%d %H:%i:%s')");
    let read = async |from: &str, fields: String| -> laravel::Result<Vec<Value>> {
        rows(format!(
            "SELECT CAST(COALESCE(JSON_ARRAYAGG(JSON_OBJECT({fields})), JSON_ARRAY()) AS CHAR) FROM (SELECT * FROM {from} LIMIT 1000) found"
        ))
        .await
    };
    let users = read(
        &format!("users WHERE id = '{user}'"),
        format!(
            "{}, {}",
            time("retention_coupon_redeemed_at"),
            time("trial_extended_at")
        ),
    )
    .await?;

    Ok(json!({
        "user": users[0],
        "subscriptions": read(
            &format!("subscriptions WHERE user_id = '{user}' ORDER BY id"),
            format!(
                "'id', id, 'stripe_id', stripe_id, 'stripe_status', stripe_status, 'stripe_price', stripe_price, 'quantity', quantity, {}, {}, {}, {}, {}",
                time("trial_ends_at"),
                time("ends_at"),
                time("pause_starts_at"),
                time("pause_resumes_at"),
                time("switches_to_monthly_at"),
            ),
        )
        .await?,
        "items": read(
            "subscription_items ORDER BY stripe_id",
            "'subscription_id', subscription_id, 'stripe_id', stripe_id, 'stripe_product', stripe_product, 'stripe_price', stripe_price, 'quantity', quantity".to_owned(),
        )
        .await?,
        "answers": read(
            "cancellation_survey_responses ORDER BY details, reason, offer_shown, offer_accepted, outcome, stripe_subscription_id",
            "'stripe_subscription_id', stripe_subscription_id, 'reason', reason, 'details', details, 'offer_shown', offer_shown, 'offer_accepted', offer_accepted, 'outcome', outcome, 'on_trial', on_trial".to_owned(),
        )
        .await?,
    }))
}

/// The fields a refused input is about.
fn fields(errors: &Value) -> Value {
    json!(errors.as_object().expect("errors").keys().collect::<Vec<_>>())
}

async fn replay_group(app: &Application, index: usize) -> laravel::Result<()> {
    let fixture: Value = serde_json::from_str(FIXTURE)?;
    let mut mismatches = Vec::new();
    let (mut steps, mut requests) = (0, 0);

    for (number, scenario) in fixture["groups"][index]["scenarios"]
        .as_array()
        .expect("scenarios")
        .iter()
        .enumerate()
    {
        app.travel_to(scenario["now"].as_str().expect("a time").parse::<Timestamp>()?);
        laravel::cache::flush().await?;
        replay(&json!([
            "DELETE FROM cache",
            "DELETE FROM cancellation_survey_responses",
            "DELETE FROM subscription_items",
            "DELETE FROM subscriptions",
            "DELETE FROM users"
        ]))
        .await?;
        replay(&scenario["sql"]).await?;
        let user_id = scenario["user"].as_str().expect("a user");
        let mut latest = String::new();

        for (step_number, step) in scenario["steps"].as_array().expect("steps").iter().enumerate() {
            steps += 1;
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

            let path = uri.replace("{answer}", &latest);
            let mut request = if step["method"] == "DELETE" {
                app.delete(path)
            } else {
                app.post(path)
            }
            .json(&step["input"])
            .header(
                "Accept",
                if sent_as == "json" {
                    "application/json"
                } else {
                    "text/html"
                },
            )
            .from("http://localhost/settings/billing")
            .acting_as(&user);
            if sent_as == "inertia" {
                request = request.header("X-Inertia", "true");
            }
            let response = request.await;

            let mut answer = json!({ "status": response.status().as_u16() });
            if let Some(location) = response.header("location") {
                answer["location"] = json!(location);
                answer["success"] = response.session("success").cloned().unwrap_or(Value::Null);
                answer["errors"] = response
                    .session("errors")
                    .map_or(Value::Null, |errors| errors["default"].clone());
                if answer["errors"].get("months").is_some() {
                    answer["errors"] = fields(&answer["errors"]);
                }
            } else if let Some(address) = response.header("x-inertia-location") {
                answer["leaves_for"] = json!(address);
            } else if sent_as == "json" {
                let mut json: Value = serde_json::from_str(&response.text())?;
                if let Some(id) = json["id"].as_str().map(str::to_owned) {
                    latest = id;
                    json["id"] = json!("{answer}");
                }
                answer["json"] = if json["errors"].is_object() {
                    fields(&json["errors"])
                } else {
                    json
                };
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

#[laravel::test(app = with_a_coupon)]
async fn the_cancel_flow_does_what_php_does(app: Application) -> laravel::Result<()> {
    replay_group(&app, 0).await
}

#[laravel::test(app = without_a_coupon)]
async fn the_cancel_flow_without_a_coupon_does_what_php_does(app: Application) -> laravel::Result<()> {
    replay_group(&app, 1).await
}

#[laravel::test(app = without_subscriptions)]
async fn the_cancel_flow_without_subscriptions_does_what_php_does(app: Application) -> laravel::Result<()> {
    replay_group(&app, 2).await
}
