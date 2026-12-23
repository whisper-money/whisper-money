//! What the cross-check of the `/subscribe` pages (`subscribe_parity.rs`) doesn't reach: the message
//! that follows a resumed user to the dashboard, the banks revoked by the free plan and a paused user kept from it, a
//! coupon Stripe turns out not to have, and the queries the second offer saves. Stripe is always faked.

use crate::support;
use app::models::{Account, BankingConnection, Transaction, User};
use laravel::db;
use laravel::http::client as http;
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::time::{SignedDuration, Timestamp};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

fn with_stripe() -> Application {
    support::with_enable_banking(app::testing::configure())
        .with_env("SUBSCRIPTIONS_ENABLED", "true")
        .with_env("SUBSCRIPTION_SECOND_OFFER", "true")
        .with_env("STRIPE_SECRET", "sk_test_fake")
        .with_env("STRIPE_API_BASE", "https://api.stripe.com")
        .create()
}

/// Resuming from the paused screen comes back to `/subscribe`, which hands its confirmation on.
#[laravel::test(app = with_stripe)]
async fn a_subscriber_reaches_the_dashboard_with_the_message_they_came_with(app: Application) -> laravel::Result<()> {
    let _stripe = http::fake().with("*", json!({ "data": [] }));
    let user = User::factory().onboarded().subscribed("active").create().await?;

    app.get("/subscribe")
        .with_session(json!({ "success": "Your plan is back.", "_flash": { "old": ["success"], "new": [] } }))
        .acting_as(&user)
        .await
        .assert_redirect_to("/dashboard")
        .assert_session_has("success", "Your plan is back.");

    Ok(())
}

#[laravel::test(app = with_stripe)]
async fn a_paused_user_is_shown_the_pause_and_never_the_way_down(app: Application) -> laravel::Result<()> {
    let _stripe = http::fake().with(
        "*",
        json!({ "data": [{ "id": "price_factory", "lookup_key": "whisper_pro_yearly" }] }),
    );
    app.travel_to("2026-12-01T10:00:00Z".parse::<Timestamp>()?);
    let mut user = User::factory().onboarded().subscribed("active").create().await?;
    let now = laravel::now().timestamp();
    update!(user {
        onboarded_at: Some(now - SignedDuration::from_hours(100))
    })
    .await?;
    let mut subscription = user.default_subscription().await?.expect("a subscription");
    update!(subscription {
        pause_starts_at: Some(now - SignedDuration::from_hours(24)),
        pause_resumes_at: Some(now + SignedDuration::from_hours(48)),
    })
    .await?;

    app.get("/subscribe")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("subscription/paused")
        .equals("auth.hasProPlan", false)
        .equals("auth.pausedSubscription.resumesAt", "2026-12-03T10:00:00+00:00")
        .equals(
            "pause",
            json!({
                "active": true,
                "startsAt": "2026-11-30T10:00:00+00:00",
                "resumesAt": "2026-12-03T10:00:00+00:00",
                "plan": { "price": 23.88, "billing_period": "year" },
            }),
        );
    app.post("/subscribe/free-plan")
        .acting_as(&user)
        .await
        .assert_forbidden();

    Ok(())
}

/// The sale goes on at the normal price, and the subscription isn't tagged with a coupon it lacks.
#[laravel::test(app = with_stripe)]
async fn a_coupon_stripe_does_not_have_never_costs_the_sale(app: Application) -> laravel::Result<()> {
    let mut user = User::factory().onboarded().create().await?;
    update!(user {
        stripe_id: Some("cus_1".to_owned()),
        second_offer_shown_at: Some(laravel::now().timestamp()),
    })
    .await?;
    let stripe = http::fake()
        .prevent_stray_requests()
        .with(
            "https://api.stripe.com/v1/prices*",
            json!({ "data": [{ "id": "price_1" }] }),
        )
        .with("https://api.stripe.com/v1/customers/cus_1", json!({ "id": "cus_1" }))
        .with(
            "https://api.stripe.com/v1/checkout/sessions",
            http::sequence()
                .push(
                    http::response()
                        .status(400)
                        .json(json!({ "error": { "code": "resource_missing", "message": "No such coupon" } })),
                )
                .push(json!({ "id": "cs_1", "url": "https://checkout.stripe.test/cs_1" })),
        );

    app.get("/subscribe/checkout?plan=yearly&source=second_offer")
        .acting_as(&user)
        .await
        .assert_status(303)
        .assert_header("location", "https://checkout.stripe.test/cs_1");

    let checkouts: Vec<Value> = stripe
        .sent()
        .iter()
        .filter(|request| request.url().ends_with("/checkout/sessions"))
        .map(|request| {
            let params: std::collections::BTreeMap<String, String> =
                url::form_urlencoded::parse(request.body()).into_owned().collect();
            json!([
                params.get("discounts[0][coupon]"),
                params.get("allow_promotion_codes"),
                params.get("subscription_data[metadata][second_offer_coupon]"),
                params.get("subscription_data[metadata][upsell_source]"),
            ])
        })
        .collect();
    assert_eq!(
        checkouts,
        [
            json!(["wm_second_offer_30_3m", null, "wm_second_offer_30_3m", "second_offer"]),
            json!([null, "true", null, "second_offer"]),
        ]
    );

    Ok(())
}

/// Every page of the app asks: a user ruled out for good must not cost a query each time, nor must the
/// backlog of one the offer isn't shown to.
#[laravel::test(app = with_stripe)]
async fn a_user_out_of_the_second_offer_costs_no_more_queries(app: Application) -> laravel::Result<()> {
    let now = laravel::now().timestamp();
    let mut user = User::factory().onboarded().create().await?;
    update!(user {
        paywall_seen_at: Some(now - SignedDuration::from_hours(24))
    })
    .await?;
    let account = create!(Account::factory() { user_id: user.id }).await?;
    let before_the_paywall = now - SignedDuration::from_hours(25);
    create!(Transaction::factory() {
        user_id: user.id, account_id: account.id, created_at: before_the_paywall, updated_at: before_the_paywall,
    })
    .await?;
    let queries = Arc::new(Mutex::new(Vec::<String>::new()));
    let heard = Arc::clone(&queries);
    db::listen(move |query| heard.lock().expect("the queries").push(query.sql.to_string()));
    let on_transactions = || {
        std::mem::take(&mut *queries.lock().expect("the queries"))
            .into_iter()
            .filter(|sql| sql.contains("transactions"))
            .count()
    };

    assert!(!user.is_eligible_for_second_offer().await?);
    assert_eq!(on_transactions(), 1);
    assert!(!user.is_eligible_for_second_offer().await?);
    assert_eq!(on_transactions(), 0);

    app.get("/settings/appearance")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("showSecondOffer", false)
        .equals("secondOfferBacklog", json!(null));
    // The header's own uncategorized count bounds the dates; the backlog's doesn't.
    let backlog: Vec<String> = queries
        .lock()
        .expect("the queries")
        .iter()
        .filter(|sql| sql.to_lowercase().contains("`category_id` is null") && !sql.contains("transaction_date"))
        .cloned()
        .collect();
    assert_eq!(backlog, Vec::<String>::new());

    Ok(())
}

#[laravel::test(app = with_stripe)]
async fn choosing_the_free_plan_revokes_every_bank_at_the_provider(app: Application) -> laravel::Result<()> {
    let provider = http::fake()
        .prevent_stray_requests()
        .with("api.enablebanking.com/sessions/*", json!({}));
    let mut user = User::factory().onboarded().create().await?;
    update!(user {
        onboarded_at: Some(laravel::now().timestamp() - SignedDuration::from_hours(4))
    })
    .await?;
    user.record_ai_consent().await?;
    for session in ["session-1", "session-2"] {
        create!(BankingConnection::factory() { user_id: user.id, session_id: Some(session.to_owned()) }).await?;
    }

    app.post("/subscribe/free-plan")
        .acting_as(&user)
        .await
        .assert_redirect_to("/dashboard");

    let mut revoked: Vec<String> = provider
        .sent()
        .iter()
        .map(|request| request.url().rsplit('/').next().unwrap_or_default().to_owned())
        .collect();
    revoked.sort();
    assert_eq!(revoked, ["session-1", "session-2"]);
    assert_eq!(user.banking_connections().count().await?, 0);
    assert!(!user.has_active_ai_consent().await?);
    // The paywall lets them through from now on.
    app.get("/dashboard").acting_as(&user).await.assert_ok();

    Ok(())
}

fn parked_return() -> Value {
    json!({ "subscription.onboarding_return": { "step": "create-account", "connect": "bank" } })
}

#[laravel::test(app = with_stripe)]
async fn a_mid_onboarding_buyer_goes_back_to_the_step_that_sent_them(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let step = app::http::app_url("/onboarding?step=create-account&connect=bank").await?;

    app.get("/subscribe/success")
        .with_session(parked_return())
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("subscription/success")
        .equals("continueUrl", step);

    Ok(())
}

/// Backing out must not land on the paywall and its survey before the user has finished setting up.
#[laravel::test(app = with_stripe)]
async fn a_buyer_who_backs_out_mid_onboarding_goes_back_to_the_step_that_sent_them(
    app: Application,
) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    app.get("/subscribe/cancel")
        .with_session(parked_return())
        .acting_as(&user)
        .await
        .assert_redirect_to("/onboarding?step=create-account&connect=bank")
        .assert_session_missing("subscription.onboarding_return");

    let user = User::find(user.id).await?.expect("the user");
    assert_eq!(user.paywall_seen_at, None);

    Ok(())
}
