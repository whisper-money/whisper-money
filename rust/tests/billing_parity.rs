//! The billing settings and Cashier's payment page against PHP: what `fixtures/billing.json` had
//! random users do, done again here from the same rows with Stripe giving the same answers, comparing
//! each response, what the session is left holding, the exact requests sent to Stripe and the rows
//! afterwards. Stripe is never reached.

use app::models::User;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use regex::Regex;
use serde_json::{Map, Value, json};

use crate::support::provider_replay::{compared, page_of, rows};
use crate::support::replay;
use crate::support::stripe_replay::{seen, stripe_answering};

const FIXTURE: &str = include_str!("fixtures/billing.json");

/// What the billing page is about, and the payment and trial banners every page shares.
const OWN_PROPS: &[&str] = &[
    "hasAiConsent",
    "hasUnpaidSubscription",
    "paymentConfirmationUrl",
    "subscription",
    "subscriptionPaymentIssue",
    "trialEndingBanner",
];

fn configured(enabled: &'static str, latam: &'static str) -> Application {
    app::testing::configure()
        .with_env("SUBSCRIPTIONS_ENABLED", enabled)
        .with_env("SUBSCRIPTION_LATAM_PRICING", latam)
        .with_env("APP_NAME", "Whisper Money")
        .with_env("APP_URL", "http://localhost")
        .with_env("DEMO_EMAIL", "demo@example.com")
        .with_env("STRIPE_KEY", "pk_test_cross_check")
        .with_env("STRIPE_SECRET", "sk_test_cross_check")
        .with_env("STRIPE_API_BASE", "https://api.stripe.com")
        .create()
}

fn with_latam() -> Application {
    configured("true", "true")
}

fn without_latam() -> Application {
    configured("true", "false")
}

fn without_subscriptions() -> Application {
    configured("false", "false")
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

/// What the payment page hands its script, its amount and its way back, checking that the rest of it
/// is one of PHP's `pages`.
fn payment_page(html: &str, pages: &Value, mismatches: &mut Vec<String>) -> laravel::Result<Value> {
    let literal = Regex::new(r"JSON\.parse\(`([^`]*)`\)")?;
    let script = literal
        .captures_iter(html)
        .map(|found| {
            // Its escapes are JSON's too.
            let json: String = serde_json::from_str(&format!("\"{}\"", &found[1]))?;
            Ok(serde_json::from_str(&json)?)
        })
        .collect::<laravel::Result<Vec<Value>>>()?;
    let skeleton = literal.replace_all(html, "§").into_owned();
    let found = |pattern: &str| -> laravel::Result<String> {
        Ok(Regex::new(pattern)?
            .captures(&skeleton)
            .map(|found| found[1].to_owned())
            .unwrap_or_default())
    };
    let (amount, redirect) = (found("Your (.*?) payment")?, found("data-redirect=\"(.*?)\"")?);
    let skeleton = skeleton
        .replace(&amount, "§")
        .replace(&format!("data-redirect=\"{redirect}\""), "§");
    let is_recorded = pages
        .as_array()
        .expect("pages")
        .iter()
        // Blade eats the line break after a directive.
        .any(|page| squeezed(page.as_str().expect("a page")) == squeezed(&skeleton));
    if !is_recorded {
        mismatches.push(format!("The payment page isn't PHP's: {skeleton}"));
    }

    Ok(json!({ "script": script, "amount": amount, "redirect": unescape(&redirect) }))
}

fn squeezed(html: &str) -> String {
    html.split_whitespace().collect()
}

/// The same characters, whichever way each side escapes them.
fn unescape(html: &str) -> String {
    [
        ("&#x27;", "'"),
        ("&#039;", "'"),
        ("&#39;", "'"),
        ("&quot;", "\""),
        ("&#34;", "\""),
        ("&lt;", "<"),
        ("&gt;", ">"),
        ("&#x2f;", "/"),
        ("&amp;", "&"),
    ]
    .into_iter()
    .fold(html.to_owned(), |html, (escaped, character)| {
        html.replace(escaped, character)
    })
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
        "'stripe_id', stripe_id".to_owned(),
    )
    .await?;

    Ok(json!({
        "stripe_id": users[0]["stripe_id"],
        "subscriptions": read(
            &format!("subscriptions WHERE user_id = '{user}' ORDER BY id"),
            format!(
                "'id', id, 'stripe_id', stripe_id, 'stripe_status', stripe_status, 'stripe_price', stripe_price, 'quantity', quantity, {}, {}",
                time("trial_ends_at"),
                time("ends_at"),
            ),
        )
        .await?,
        "items": read(
            "subscription_items ORDER BY stripe_id",
            "'subscription_id', subscription_id, 'stripe_id', stripe_id, 'stripe_product', stripe_product, 'stripe_price', stripe_price, 'quantity', quantity".to_owned(),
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
        // The fixture's autoincrement ids start over in each scenario, and some of its users are alike.
        replay(&json!([
            "DELETE FROM cache",
            "DELETE FROM subscription_items",
            "DELETE FROM subscriptions",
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

            let request = if method == "POST" { app.post(uri) } else { app.get(uri) };
            let response = request
                .header("Accept", "text/html")
                .from("http://localhost/settings/billing")
                .acting_as(&user)
                .await;

            let status = response.status().as_u16();
            let mut answer = json!({ "status": status });
            if let Some(location) = response.header("location") {
                answer["location"] = json!(location);
                answer["success"] = response.session("success").cloned().unwrap_or(Value::Null);
                answer["errors"] = response
                    .session("errors")
                    .map_or(Value::Null, |errors| errors["default"].clone());
            } else if uri.starts_with("/stripe/") && status == 200 {
                answer["payment"] = payment_page(&response.text(), &fixture["pages"], &mut mismatches)?;
            } else if let Some(page) = page(&response.text()) {
                answer["page"] = page;
            }
            let mut expected = step["response"].clone();
            if let Some(redirect) = expected["payment"]["redirect"].as_str().map(unescape) {
                expected["payment"]["redirect"] = json!(redirect);
            }
            compared(&label, &answer, &expected, &mut mismatches);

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

#[laravel::test(app = with_latam)]
async fn billing_does_what_was_recorded(app: Application) -> laravel::Result<()> {
    replay_group(&app, 0).await
}

#[laravel::test(app = without_latam)]
async fn billing_without_the_latam_price_does_what_was_recorded(app: Application) -> laravel::Result<()> {
    replay_group(&app, 1).await
}

#[laravel::test(app = without_subscriptions)]
async fn billing_without_subscriptions_does_what_was_recorded(app: Application) -> laravel::Result<()> {
    replay_group(&app, 2).await
}
