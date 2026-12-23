//! What the cross-check of the billing settings (`billing_parity.rs`) doesn't reach: a move to the
//! standard price asked for twice, the limit on asking, and the ways out of the app that PHP's
//! `parse_url()` misses on the payment page; and what the PHP tests can't ask of the Rust server, for
//! they compare addresses on their own host or seed the session or the cache. Stripe is always faked.

use std::future::{IntoFuture, poll_fn};
use std::task::Poll;

use app::models::{FailedInvoice, User};
use laravel::http::client as http;
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::time::ToSpan;
use serde_json::{Value, json};

fn with_stripe() -> Application {
    app::testing::configure()
        .with_env("SUBSCRIPTIONS_ENABLED", "true")
        .with_env("STRIPE_SECRET", "sk_test_fake")
        .with_env("STRIPE_API_BASE", "https://api.stripe.com")
        .create()
}

async fn latam_subscriber() -> laravel::Result<User> {
    let mut user = User::factory().onboarded().subscribed("active").create().await?;
    update!(user {
        stripe_id: Some("cus_1".to_owned())
    })
    .await?;
    let mut subscription = user.default_subscription().await?.expect("a subscription");
    update!(subscription {
        stripe_price: Some("price_latam".to_owned())
    })
    .await?;

    Ok(user)
}

fn on_price(price: &str) -> Value {
    json!({
        "id": "sub_1",
        "status": "active",
        "items": { "data": [{ "id": "si_1", "quantity": 1, "price": { "id": price, "product": "prod_1" } }] },
    })
}

/// A double click charges the difference once: by the second request the plan is the standard one.
#[laravel::test(app = with_stripe)]
async fn moving_to_the_standard_plan_twice_charges_once(app: Application) -> laravel::Result<()> {
    let stripe = http::fake()
        .prevent_stray_requests()
        .with(
            "https://api.stripe.com/v1/prices*",
            json!({ "data": [
                { "id": "price_latam", "lookup_key": "whisper_pro_latam_monthly" },
            ] }),
        )
        .with(
            "https://api.stripe.com/v1/subscriptions/*",
            http::sequence()
                .push(on_price("price_latam"))
                .push(on_price("price_standard")),
        );
    let user = latam_subscriber().await?;

    app.post("/settings/billing/swap-to-standard")
        .acting_as(&user)
        .await
        .assert_redirect_to("/settings/billing")
        .assert_session_has(
            "success",
            "You are on the standard plan now. You can connect your banks.",
        );
    app.post("/settings/billing/swap-to-standard")
        .acting_as(&user)
        .await
        .assert_forbidden();

    let charges = stripe
        .sent()
        .iter()
        .filter(|request| request.method().as_str() == "POST")
        .count();
    assert_eq!(charges, 1);

    Ok(())
}

/// The card is charged, so the plan must follow though the browser has gone by then.
#[laravel::test(app = with_stripe)]
async fn a_move_the_browser_leaves_halfway_is_finished(app: Application) -> laravel::Result<()> {
    let stripe = stripe_prices().with(
        "https://api.stripe.com/v1/subscriptions/*",
        on_price("price_high_yearly"),
    );
    let user = latam_subscriber().await?;
    let mut subscription = user.default_subscription().await?.expect("a subscription");
    update!(subscription {
        stripe_price: Some("price_latam_yearly".to_owned())
    })
    .await?;

    let mut request = Box::pin(
        app.post("/settings/billing/swap-to-standard")
            .acting_as(&user)
            .into_future(),
    );
    poll_fn(|context| {
        let charged = stripe.sent().iter().any(|request| request.method().as_str() == "POST");
        if charged || request.as_mut().poll(context).is_ready() {
            return Poll::Ready(());
        }

        Poll::Pending
    })
    .await;
    drop(request);

    for _ in 0..2_000 {
        if subscription
            .fresh()
            .await?
            .expect("the subscription")
            .stripe_price
            .as_deref()
            == Some("price_high_yearly")
        {
            return Ok(());
        }
    }

    panic!("the plan stayed as it was after the charge");
}

#[laravel::test(app = with_stripe)]
async fn asking_over_and_over_is_held_back(app: Application) -> laravel::Result<()> {
    let _stripe = http::fake().prevent_stray_requests();
    let user = User::factory().onboarded().create().await?;

    // The limit is one for the three of them.
    let paths = ["cancel-unpaid", "resume", "swap-to-standard"].map(|path| format!("/settings/billing/{path}"));
    for path in paths.iter().cycle().take(6) {
        assert_ne!(app.post(path).acting_as(&user).await.status(), 429, "{path}");
    }
    for path in &paths {
        app.post(path).acting_as(&user).await.assert_too_many_requests();
    }

    Ok(())
}

/// A browser goes to `evil.example` from each of these, though PHP reads no host in them.
#[laravel::test(app = with_stripe)]
async fn the_payment_page_never_leads_out_of_the_app(app: Application) -> laravel::Result<()> {
    let _stripe = http::fake().prevent_stray_requests().with(
        "https://api.stripe.com/v1/payment_intents/pi_1*",
        json!({ "id": "pi_1", "amount": 4999, "currency": "eur", "status": "requires_action" }),
    );

    // Anyone holding the payment's address may open it, signed in or not.
    app.get("/stripe/payment/pi_1?redirect=/settings/billing")
        .await
        .assert_ok()
        .assert_header("Cache-Control", "no-cache, private")
        .assert_see("Your 49,99\u{A0}€ payment")
        .assert_see_html("data-redirect=\"http://localhost/settings/billing\"");

    for redirect in [
        "https:///evil.example/steal",
        "/\\evil.example/steal",
        "http://evil.example\\@localhost/",
        "https:evil.example",
    ] {
        let query = url::form_urlencoded::byte_serialize(redirect.as_bytes()).collect::<String>();

        app.get(format!("/stripe/payment/pi_1?redirect={query}"))
            .await
            .assert_forbidden();
    }

    Ok(())
}

/// Stripe's price map, with the ids a subscription may be on.
fn stripe_prices() -> http::HttpFake {
    http::fake().prevent_stray_requests().with(
        "https://api.stripe.com/v1/prices*",
        json!({ "data": [
            { "id": "price_latam_monthly", "lookup_key": "whisper_pro_latam_monthly" },
            { "id": "price_latam_yearly", "lookup_key": "whisper_pro_latam_yearly" },
            { "id": "price_high_yearly", "lookup_key": "whisper_pro_yearly_high" },
        ] }),
    )
}

#[laravel::test(app = with_stripe)]
async fn billing_offers_the_standard_plan_only_to_a_latam_subscriber(app: Application) -> laravel::Result<()> {
    let _stripe = stripe_prices();
    let user = latam_subscriber().await?;
    let mut subscription = user.default_subscription().await?.expect("a subscription");

    for (price, upgrade) in [
        (
            "price_latam_yearly",
            json!({ "price": 53.94, "billing_period": "year" }),
        ),
        (
            "price_latam_monthly",
            json!({ "price": 8.99, "billing_period": "month" }),
        ),
        ("price_high_yearly", Value::Null),
    ] {
        update!(subscription {
            stripe_price: Some(price.to_owned())
        })
        .await?;

        app.get("/settings/billing")
            .acting_as(&user)
            .await
            .assert_inertia()
            .equals("subscription.standardUpgrade", upgrade);
    }

    Ok(())
}

const PORTAL_FLOW: &str = "http://localhost/settings/billing/portal?flow=payment_method_update";

#[laravel::test(app = with_stripe)]
async fn a_past_due_plan_asks_for_another_card(app: Application) -> laravel::Result<()> {
    let _stripe = stripe_prices();
    let user = User::factory().onboarded().subscribed("past_due").create().await?;

    app.get("/dashboard")
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("subscriptionPaymentIssue.status", "past_due")
        .equals("subscriptionPaymentIssue.action_url", PORTAL_FLOW);

    Ok(())
}

#[laravel::test(app = with_stripe)]
async fn a_payment_held_for_3d_secure_asks_to_confirm_it_on_the_payment_page(app: Application) -> laravel::Result<()> {
    let _stripe = stripe_prices();
    let page = "http://localhost/stripe/payment/pi_confirm_me?redirect=http%3A%2F%2Flocalhost%2Fsettings%2Fbilling";

    for status in ["past_due", "incomplete"] {
        let user = User::factory().onboarded().subscribed(status).create().await?;
        let subscription = user.default_subscription().await?.expect("a subscription");
        create!(FailedInvoice::factory().awaiting_confirmation("pi_confirm_me") {
            user_id: user.id,
            stripe_subscription_id: &subscription.stripe_id,
        })
        .await?;

        app.get("/settings/billing")
            .acting_as(&user)
            .await
            .assert_inertia()
            .equals("subscriptionPaymentIssue.status", "requires_action")
            .equals("subscriptionPaymentIssue.action_url", page)
            .equals("paymentConfirmationUrl", page);
    }

    Ok(())
}

#[laravel::test(app = with_stripe)]
async fn a_logged_out_reader_is_asked_to_log_in_and_lands_back_on_the_portal(app: Application) {
    app.get("/settings/billing/portal?utm_content=first&flow=payment_method_update")
        .await
        .assert_redirect_to("/login?utm_content=first")
        .assert_session_has("url.intended", format!("{PORTAL_FLOW}&utm_content=first"));
}

/// The portal goes on to Stripe, where the login form's XHR can't follow.
#[laravel::test(app = with_stripe)]
async fn logging_in_on_the_way_to_the_portal_leaves_inertia_with_a_full_page_visit(
    app: Application,
) -> laravel::Result<()> {
    let user = User::factory().without_two_factor().create().await?;

    app.post("/login")
        .with_session(json!({ "url": { "intended": PORTAL_FLOW } }))
        .header("X-Inertia", "true")
        .form([("email", user.email.as_str()), ("password", "password")])
        .await
        .assert_status(409)
        .assert_header("X-Inertia-Location", PORTAL_FLOW);

    Ok(())
}

#[laravel::test(app = with_stripe)]
async fn a_stripe_outage_is_asked_about_again_a_few_minutes_later(app: Application) -> laravel::Result<()> {
    let stripe = http::fake().with(
        "*",
        http::response()
            .status(500)
            .json(json!({ "error": { "message": "Down" } })),
    );
    let user = latam_subscriber().await?;

    for (minutes_later, asked) in [(0, 1), (0, 1), (6, 2)] {
        app.travel(minutes_later.minutes());
        app.get("/settings/billing")
            .acting_as(&user)
            .await
            .assert_ok()
            .assert_inertia()
            .equals("subscription.plan", Value::Null);
        assert_eq!(stripe.sent().len(), asked);
    }

    Ok(())
}

#[laravel::test(app = with_stripe)]
async fn only_the_users_own_subscription_is_resumed(app: Application) -> laravel::Result<()> {
    let _stripe = http::fake().prevent_stray_requests();
    let owner = latam_subscriber().await?;
    let mut subscription = owner.default_subscription().await?.expect("a subscription");
    update!(subscription {
        ends_at: Some(laravel::now().plus(3.days()).timestamp())
    })
    .await?;
    let stranger = User::factory().onboarded().create().await?;

    app.post("/settings/billing/resume")
        .acting_as(&stranger)
        .from("http://localhost/settings/billing")
        .await
        .assert_redirect_back_with_errors(&["resume"]);

    let subscription = subscription.fresh().await?.expect("the subscription");
    assert!(subscription.on_grace_period());

    Ok(())
}
