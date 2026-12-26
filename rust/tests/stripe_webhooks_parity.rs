//! Stripe's webhooks against PHP: the series of deliveries `fixtures/stripe-webhooks-by-php.php`
//! made to random users, made again here from the same rows with Stripe giving the same answers,
//! comparing each response, the exact requests sent to Stripe, and the subscriptions, their items,
//! the users' billing columns and the survey answers afterwards. Stripe is never reached.

use hmac::{Hmac, KeyInit, Mac};
use laravel::http::client as http;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};
use sha2::Sha256;

use crate::support::provider_replay::{compared, rows};
use crate::support::replay;

const FIXTURE: &str = include_str!("fixtures/stripe-webhooks-by-php.json");

fn with_stripe() -> Application {
    app::testing::configure()
        .with_env("SUBSCRIPTIONS_ENABLED", "true")
        .with_env("STRIPE_SECRET", "sk_test_cross_check")
        .with_env("STRIPE_API_BASE", "https://api.stripe.com")
        .with_env("STRIPE_WEBHOOK_SECRET", "whsec_cross_check")
        .with_env("STRIPE_WEBHOOK_TOLERANCE", "300")
        .create()
}

/// The `Stripe-Signature` of a delivery, made as the fixture made it.
fn signature(kind: &str, body: &str, secret: &str) -> Option<String> {
    let now = laravel::now().timestamp().as_second();
    let sign = |body: &str, secret: &str, at: i64| {
        let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("a key");
        mac.update(format!("{at}.{body}").as_bytes());
        Some(format!("t={at},v1={}", hex::encode(mac.finalize().into_bytes())))
    };

    match kind {
        "valid" => sign(body, secret, now),
        "wrong secret" => sign(body, "whsec_other", now),
        "stale" => sign(body, secret, now - 400),
        "other body" => sign(&format!("{body} "), secret, now),
        "missing" => None,
        other => panic!("an unknown signature: {other}"),
    }
}

/// Stripe answering `answers` by method and path, and a missing object for the rest.
fn stripe_answering(answers: &Value) -> http::HttpFake {
    let answers = answers.clone();

    http::fake().with("*", move |request: &http::Request| {
        let path = path_of(request.url());
        let answer = &answers[format!("{} {path}", request.method().as_str().to_lowercase())];
        if answer.is_null() {
            let missing = json!({ "error": { "code": "resource_missing", "message": "No such object" } });
            return http::response().status(404).json(missing);
        }

        http::response().status(200).json(answer["json"].clone())
    })
}

fn path_of(url: &str) -> String {
    url::Url::parse(url).expect("a URL").path().to_owned()
}

/// A request as the fixture records it. `retries` is what the SDK is told, which here shows as the
/// idempotency key a write sent more than once needs.
fn seen(request: &http::Request) -> Value {
    let url = url::Url::parse(request.url()).expect("a URL");
    let params: Vec<(String, String)> = if request.method().as_str() == "POST" {
        assert!(
            request.header("Idempotency-Key").is_some_and(|key| !key.is_empty()),
            "a write has a key"
        );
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
        "retries": 3,
    })
}

/// The rows a webhook can change, as the fixture's `$effects` reads them.
async fn effects(users: &Value) -> laravel::Result<Value> {
    let ids: Vec<String> = users
        .as_array()
        .expect("users")
        .iter()
        .map(|id| format!("'{}'", id.as_str().expect("an id")))
        .collect();
    let ids = ids.join(", ");
    let time = |column: &str| format!("DATE_FORMAT({column}, '%Y-%m-%d %H:%i:%s')");
    let read = async |table: &str, columns: &[(&str, String)], key: &str| -> laravel::Result<Value> {
        let fields: Vec<String> = columns.iter().map(|(name, sql)| format!("'{name}', {sql}")).collect();
        let mut found = rows(format!(
            "SELECT CAST(COALESCE(JSON_ARRAYAGG(JSON_OBJECT({})), JSON_ARRAY()) AS CHAR) FROM {table} IN ({ids})",
            fields.join(", ")
        ))
        .await?;
        found.sort_by_cached_key(|row| row[key].as_str().unwrap_or_default().to_owned());

        Ok(json!(found))
    };
    let plain = |name: &'static str| (name, name.to_owned());
    let timed = |name: &'static str| (name, time(name));

    Ok(json!({
        "users": read(
            "users WHERE id",
            &[plain("id"), plain("stripe_id"), plain("pm_type"), plain("pm_last_four"), timed("trial_ends_at"), timed("updated_at")],
            "id",
        ).await?,
        "subscriptions": read(
            "subscriptions WHERE user_id",
            &[
                plain("user_id"), plain("type"), plain("stripe_id"), plain("stripe_status"), plain("stripe_price"),
                plain("upsell_source"), plain("preselected_plan"), plain("quantity"), timed("trial_ends_at"),
                timed("ends_at"), timed("pause_starts_at"), timed("pause_resumes_at"), timed("switches_to_monthly_at"), timed("refunded_at"),
                timed("created_at"), timed("updated_at"),
            ],
            "stripe_id",
        ).await?,
        "items": read(
            "subscription_items i JOIN subscriptions s ON s.id = i.subscription_id WHERE s.user_id",
            &[
                ("subscription", "s.stripe_id".to_owned()), ("stripe_id", "i.stripe_id".to_owned()),
                ("stripe_product", "i.stripe_product".to_owned()), ("stripe_price", "i.stripe_price".to_owned()),
                ("quantity", "i.quantity".to_owned()), ("created_at", time("i.created_at")),
                ("updated_at", time("i.updated_at")),
            ],
            "stripe_id",
        ).await?,
        "answers": read(
            "free_plan_survey_responses WHERE user_id",
            &[plain("id"), timed("converted_at"), timed("updated_at")],
            "id",
        ).await?,
    }))
}

/// The requests with the ones for a subscription's items in order of path: both apps read the items
/// in no order, so MySQL's choice of index settles which is asked for first.
fn items_in_order(mut sent: Vec<Value>) -> Vec<Value> {
    let path = |request: &Value| request["path"].as_str().unwrap_or_default().to_owned();
    for requests in sent.chunk_by_mut(|a, b| {
        [a, b]
            .iter()
            .all(|request| path(request).starts_with("/v1/subscription_items/"))
    }) {
        requests.sort_by_key(path);
    }

    sent
}

#[laravel::test(app = with_stripe)]
async fn webhooks_do_what_php_does(app: Application) -> laravel::Result<()> {
    let fixture: Value = serde_json::from_str(FIXTURE)?;
    let secret = fixture["secret"].as_str().expect("a secret");
    app.travel_to("2026-12-01T10:00:00Z".parse::<Timestamp>()?);
    // What the webhooks queue (the message to Discord) is `dunning_parity.rs`'s to check.
    let _queue = laravel::queue::fake();
    let mut mismatches = Vec::new();
    let (mut steps, mut requests) = (0, 0);

    for (number, scenario) in fixture["scenarios"].as_array().expect("scenarios").iter().enumerate() {
        // The fixture's ids count up in PHP's database, over the ones given here to earlier rows.
        replay(&json!(["DELETE FROM subscription_items", "DELETE FROM subscriptions"])).await?;
        replay(&scenario["sql"]).await?;

        for (index, step) in scenario["steps"].as_array().expect("steps").iter().enumerate() {
            steps += 1;
            let body = step["body"].as_str().expect("a body");
            let label = format!("scenario {number}, step {index}");
            let stripe = stripe_answering(&step["answers"]);

            let mut delivery = app
                .post("/stripe/webhook")
                .body(body.to_owned())
                .header("Content-Type", "application/json; charset=utf-8")
                .header("Accept", "*/*; q=0.5, application/xml");
            if let Some(header) = signature(step["signature"].as_str().expect("a signature"), body, secret) {
                delivery = delivery.header("Stripe-Signature", header);
            }
            let response = delivery.await;

            let status = response.status().as_u16();
            let answer = json!({ "status": status, "body": (status == 200).then(|| response.text()) });
            compared(&label, &answer, &step["response"], &mut mismatches);
            let sent: Vec<Value> = stripe.sent().iter().map(seen).collect();
            requests += sent.len();
            let expected = step["sent"].as_array().expect("requests").clone();
            compared(
                &format!("{label} sent"),
                &json!(items_in_order(sent)),
                &json!(items_in_order(expected)),
                &mut mismatches,
            );
            compared(
                &format!("{label} effects"),
                &effects(&scenario["users"]).await?,
                &step["effects"],
                &mut mismatches,
            );
        }
    }

    eprintln!(
        "{steps} webhooks, {requests} requests to Stripe, {} mismatches",
        mismatches.len()
    );
    assert!(
        mismatches.is_empty(),
        "{}",
        mismatches.iter().take(40).cloned().collect::<Vec<_>>().join("\n")
    );

    Ok(())
}
