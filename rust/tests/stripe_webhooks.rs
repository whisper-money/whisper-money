//! What the cross-check of Stripe's webhooks (`stripe_webhooks_parity.rs`) doesn't reach: requests
//! Stripe has to be asked twice, which the PHP SDK's stand-in there replaces, Stripe being down,
//! the events about a deleted owner PHP fails on and Rust doesn't, and an install without a webhook secret.

use app::jobs::drip::SendTrialEndingEmailJob;
use app::models::{Subscription, User};
use laravel::foundation::ApplicationBuilder;
use laravel::http::client as http;
use laravel::queue;
use laravel::testing::prelude::*;
use laravel::time::{SignedDuration, Timestamp};
use serde_json::{Value, json};

use crate::support::{during_a_backup, with_a_short_request_limit};

fn with_stripe() -> Application {
    stripe_app().create()
}

fn with_stripe_and_a_short_request_limit() -> Application {
    with_a_short_request_limit(stripe_app()).create()
}

fn stripe_app() -> ApplicationBuilder {
    app::testing::configure()
        .with_env("SUBSCRIPTIONS_ENABLED", "true")
        .with_env("STRIPE_SECRET", "sk_test_fake")
        .with_env("STRIPE_API_BASE", "https://api.stripe.com")
        // Unsigned deliveries: the signature is tested with the handler and in the cross-check.
        .with_env("STRIPE_WEBHOOK_SECRET", "")
}

fn with_a_webhook_secret() -> Application {
    app::testing::configure()
        .with_env("STRIPE_WEBHOOK_SECRET", "whsec_test")
        .create()
}

async fn customer() -> laravel::Result<(User, Subscription)> {
    let mut user = User::factory().subscribed("active").create().await?;
    laravel::model::update!(user {
        stripe_id: Some("cus_1".to_owned())
    })
    .await?;
    let subscription = user.default_subscription().await?.expect("a subscription");

    Ok((user, subscription))
}

async fn paused_customer() -> laravel::Result<(User, Subscription)> {
    let (user, mut subscription) = customer().await?;
    let now = laravel::now().timestamp();
    laravel::model::update!(subscription {
        pause_starts_at: Some(now - SignedDuration::from_hours(24)),
        pause_resumes_at: None::<Timestamp>,
    })
    .await?;

    Ok((user, subscription))
}

fn paid_on_session(subscription: &str) -> Value {
    json!({ "type": "invoice.payment_succeeded", "data": { "object": {
        "id": "in_1",
        "customer": "cus_1",
        "parent": { "subscription_details": {
            "subscription": subscription,
            "metadata": { "is_on_session_checkout": "1" },
        } },
    } } })
}

fn renewed(subscription: &str) -> Value {
    json!({ "type": "customer.subscription.updated", "data": { "object": {
        "id": subscription,
        "customer": "cus_1",
        "status": "active",
        "items": { "data": [{ "id": "si_1", "price": { "id": "price_factory", "product": "prod_1" } }] },
    } } })
}

#[laravel::test(app = with_stripe)]
async fn a_write_stripe_did_not_answer_is_sent_again_under_the_same_key(app: Application) -> laravel::Result<()> {
    customer().await?;
    let stripe = http::fake().prevent_stray_requests().with(
        "https://api.stripe.com/v1/subscriptions/sub_1",
        http::sequence()
            .push(http::failed_connection())
            .push(500)
            .push(json!({ "id": "sub_1" })),
    );

    app.post("/stripe/webhook")
        .json(paid_on_session("sub_1"))
        .await
        .assert_ok();

    let keys: Vec<_> = stripe
        .sent()
        .iter()
        .map(|request| request.header("Idempotency-Key").map(str::to_owned))
        .collect();
    assert_eq!(keys.len(), 3);
    assert!(keys[0].is_some() && keys.iter().all(|key| *key == keys[0]), "{keys:?}");

    Ok(())
}

#[laravel::test(app = with_stripe)]
async fn stripe_is_asked_again_only_when_it_may_help(app: Application) -> laravel::Result<()> {
    customer().await?;
    let told = |header: &'static str| http::response().status(500).header("Stripe-Should-Retry", header);

    for (answer, times) in [
        (http::response().status(503), 4),
        (http::response().status(409), 4),
        (http::response().status(402), 1),
        (told("false"), 1),
        (http::response().status(400).header("Stripe-Should-Retry", "true"), 4),
    ] {
        let stripe = http::fake().with("*", answer);
        // Stripe gets a 500, so it delivers the event again.
        app.post("/stripe/webhook")
            .json(paid_on_session("sub_1"))
            .await
            .assert_status(500);
        stripe.assert_sent_count(times);
    }

    Ok(())
}

#[laravel::test(app = with_stripe)]
async fn a_pause_stays_as_it_is_while_stripe_is_down(app: Application) -> laravel::Result<()> {
    let (user, subscription) = paused_customer().await?;
    let stripe = http::fake().with("*", http::failed_connection());

    app.post("/stripe/webhook")
        .json(renewed(&subscription.stripe_id))
        .await
        .assert_ok();

    stripe.assert_sent_count(4);
    assert!(user.has_paused_subscription().await?);

    Ok(())
}

#[laravel::test(app = with_stripe)]
async fn the_pause_of_a_deleted_owner_is_left_alone(app: Application) -> laravel::Result<()> {
    let (mut user, subscription) = paused_customer().await?;
    user.mark_as_deleted().await?;
    let stripe = http::fake();

    app.post("/stripe/webhook")
        .json(renewed(&subscription.stripe_id))
        .await
        .assert_ok();

    stripe.assert_nothing_sent();

    Ok(())
}

#[laravel::test(app = with_stripe)]
async fn a_deleted_owners_cancellation_is_recorded(app: Application) -> laravel::Result<()> {
    let (mut user, subscription) = customer().await?;
    app.post("/stripe/webhook")
        .json(renewed(&subscription.stripe_id))
        .await
        .assert_ok();
    user.mark_as_deleted().await?;
    let period_end = laravel::now().timestamp().as_second() + 86_400;
    let _stripe = http::fake().prevent_stray_requests().with(
        "https://api.stripe.com/v1/subscription_items/si_1",
        json!({ "id": "si_1", "current_period_end": period_end }),
    );
    let mut cancelled = renewed(&subscription.stripe_id);
    cancelled["data"]["object"]["cancel_at_period_end"] = json!(true);

    app.post("/stripe/webhook").json(cancelled).await.assert_ok();

    let ends_at = Subscription::find(subscription.id).await?.expect("the row").ends_at;
    assert_eq!(ends_at.map(|ends_at| ends_at.as_second()), Some(period_end));

    Ok(())
}

#[laravel::test(app = with_stripe)]
async fn a_subscription_whose_items_fail_is_not_kept_without_them(app: Application) -> laravel::Result<()> {
    customer().await?;
    let mut created = renewed("sub_new");
    created["type"] = json!("customer.subscription.created");
    let items = &created["data"]["object"]["items"]["data"];
    let whole = json!([items[0], { "id": "si_2", "price": { "id": "price_2", "product": "prod_1" } }]);
    let broken = json!([items[0], { "id": "si_2", "price": { "id": "price_2" } }]);

    created["data"]["object"]["items"]["data"] = broken;
    app.post("/stripe/webhook")
        .json(created.clone())
        .await
        .assert_status(500);
    created["data"]["object"]["items"]["data"] = whole;
    app.post("/stripe/webhook").json(created).await.assert_ok();

    let subscription = Subscription::query()
        .filter(Subscription::stripe_id.eq("sub_new"))
        .first()
        .await?
        .expect("the subscription");
    assert_eq!(subscription.items().count().await?, 2);

    Ok(())
}

#[laravel::test(app = with_a_webhook_secret)]
async fn an_unsigned_delivery_changes_nothing(app: Application) -> laravel::Result<()> {
    let (user, subscription) = customer().await?;
    let ended = json!({ "type": "customer.subscription.deleted", "data": { "object": {
        "id": subscription.stripe_id,
        "customer": "cus_1",
    } } });

    app.post("/stripe/webhook").json(ended).await.assert_status(403);

    assert!(user.default_subscription().await?.expect("a subscription").is_active());

    Ok(())
}

/// The nightly backup locks every table for minutes: the event waits for it, and is not cut short
/// between two of its writes.
#[laravel::test(app = with_stripe_and_a_short_request_limit)]
async fn an_event_that_arrives_during_the_backup_is_still_handled(app: Application) -> laravel::Result<()> {
    customer().await?;
    let queue = queue::fake();
    let trial_will_end = json!({
        "id": "evt_1",
        "type": "customer.subscription.trial_will_end",
        "data": { "object": { "id": "sub_1", "customer": "cus_1", "trial_end": 1_798_848_000 } },
    });

    during_a_backup("cache", app.post("/stripe/webhook").json(trial_will_end))
        .await?
        .assert_ok();

    assert_eq!(queue.pushed::<SendTrialEndingEmailJob>().len(), 1);

    Ok(())
}
