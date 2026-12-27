//! What the cross-check of the cancel flow (`cancellation_parity.rs`) doesn't reach: two requests at
//! once, a browser that leaves halfway, the limit on asking, an address that is no answer's and the
//! way back to a page other than the billing settings. Stripe is always faked.

use app::actions::subscriptions;
use app::enums::{CancellationOutcome, CancellationReason};
use app::models::{CancellationSurveyResponse, User};
use laravel::cache;
use laravel::http::client as http;
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::time::{Timestamp, ToSpan};
use serde_json::json;

use crate::support::stripe_replay::leave_once_written;

fn with_stripe() -> Application {
    app::testing::configure()
        .with_env("SUBSCRIPTIONS_ENABLED", "true")
        .with_env("STRIPE_SECRET", "sk_test_fake")
        .with_env("STRIPE_API_BASE", "https://api.stripe.com")
        .create()
}

/// A subscriber on a trial, with their open answer.
async fn leaving_subscriber() -> laravel::Result<(User, CancellationSurveyResponse)> {
    let user = User::factory().onboarded().subscribed("trialing").create().await?;
    let mut subscription = user.default_subscription().await?.expect("a subscription");
    update!(subscription {
        trial_ends_at: Some(laravel::now().plus(5.days()).timestamp())
    })
    .await?;
    let answer = create!(CancellationSurveyResponse::factory() {
        user_id: user.id,
        stripe_subscription_id: &subscription.stripe_id,
        reason: CancellationReason::Other,
    })
    .await?;

    Ok((user, answer))
}

fn step(answer: &CancellationSurveyResponse, step: &str) -> String {
    format!("/settings/billing/cancellation/{}/{step}", answer.id)
}

fn stripe() -> http::HttpFake {
    http::fake().prevent_stray_requests().with(
        "https://api.stripe.com/v1/subscriptions/*",
        json!({ "id": "sub_1", "status": "trialing", "discounts": [], "items": { "data": [] } }),
    )
}

#[laravel::test(app = with_stripe)]
async fn a_step_already_running_for_the_same_answer_is_refused(app: Application) -> laravel::Result<()> {
    let stripe = stripe();
    let (user, answer) = leaving_subscriber().await?;
    let running = cache::lock(&format!("cancellation-flow:{}", answer.id), 30.seconds())?;
    assert!(running.acquire().await?);

    app.post(step(&answer, "cancel"))
        .acting_as(&user)
        .await
        .assert_status(409);
    assert!(stripe.sent().is_empty());

    running.release().await?;
    app.post(step(&answer, "cancel"))
        .acting_as(&user)
        .await
        .assert_redirect_to("/settings/billing");
    // A step lets go of the answer: what refuses the next one is that the flow has ended.
    let released = cache::lock(&format!("cancellation-flow:{}", answer.id), 30.seconds())?;
    assert!(released.acquire().await?);

    Ok(())
}

/// Stripe has the cancellation, so the plan and the answer must follow though the browser has gone.
#[laravel::test(app = with_stripe)]
async fn a_cancellation_the_browser_leaves_halfway_is_finished(app: Application) -> laravel::Result<()> {
    let stripe = stripe();
    let (user, answer) = leaving_subscriber().await?;

    leave_once_written(app.post(step(&answer, "cancel")).acting_as(&user), &stripe).await;

    for _ in 0..2_000 {
        if answer.fresh().await?.expect("the answer").outcome == Some(CancellationOutcome::Canceled) {
            let subscription = user.default_subscription().await?.expect("a subscription");
            assert_eq!(subscription.ends_at, subscription.trial_ends_at);

            return Ok(());
        }
    }

    panic!("the answer stayed open after the cancellation");
}

/// Another request may take the user's one discount, or their one extension, between the check and the
/// claim: `user` is the row as it was read before.
#[laravel::test(app = with_stripe)]
async fn an_offer_taken_meanwhile_is_not_given_twice(_app: Application) -> laravel::Result<()> {
    let stripe = stripe();
    let (user, _) = leaving_subscriber().await?;
    let mut subscription = user.default_subscription().await?.expect("a subscription");
    let now = laravel::now().timestamp();
    update!(User::query().filter(User::id.eq(user.id)) {
        retention_coupon_redeemed_at: Some(now),
        trial_extended_at: Some(now),
    })
    .await?;

    assert!(!subscriptions::apply_retention_coupon(&user, &subscription).await?);
    assert_eq!(
        subscriptions::extend_trial(&user, &mut subscription, false).await?,
        None
    );
    assert!(stripe.sent().is_empty());

    Ok(())
}

#[laravel::test(app = with_stripe)]
async fn an_address_that_is_no_answers_is_not_found(app: Application) -> laravel::Result<()> {
    let _stripe = stripe();
    let (user, _) = leaving_subscriber().await?;

    for step in ["retention-coupon", "switch-to-yearly", "extend-trial", "cancel"] {
        app.post(format!("/settings/billing/cancellation/not-an-answer/{step}"))
            .acting_as(&user)
            .await
            .assert_not_found();
    }

    Ok(())
}

#[laravel::test(app = with_stripe)]
async fn answering_over_and_over_is_held_back(app: Application) -> laravel::Result<()> {
    let _stripe = stripe();
    let user = User::factory().onboarded().create().await?;

    for _ in 0..10 {
        app.post("/settings/billing/cancellation")
            .json(json!({ "reason": "other" }))
            .acting_as(&user)
            .await
            .assert_status(409);
    }
    app.post("/settings/billing/cancellation")
        .json(json!({ "reason": "other" }))
        .acting_as(&user)
        .await
        .assert_too_many_requests();

    Ok(())
}

/// From the paused screen the user goes back there, which sends a plan that is on again to the
/// dashboard with the message (`subscribe.rs`).
#[laravel::test(app = with_stripe)]
async fn a_plan_resumed_from_the_paused_screen_goes_back_there(app: Application) -> laravel::Result<()> {
    let _stripe = stripe();
    let user = User::factory().onboarded().subscribed("active").create().await?;
    let mut subscription = user.default_subscription().await?.expect("a subscription");
    update!(subscription {
        pause_starts_at: Some(laravel::now().minus(2.days()).timestamp()),
        pause_resumes_at: Some(laravel::now().plus(28.days()).timestamp()),
    })
    .await?;

    app.post("/settings/billing/pause/resume")
        .from("http://localhost/subscribe")
        .acting_as(&user)
        .await
        .assert_redirect_to("http://localhost/subscribe")
        .assert_session_has("success", "Welcome back: Standard is on again.");

    Ok(())
}

/// MySQL rounds a fraction of a second up, which would leave the plan running for that long: the billing
/// page the user lands on would offer to keep it.
#[laravel::test(app = with_stripe)]
async fn a_plan_cancelled_inside_its_pause_has_ended_by_the_next_page(app: Application) -> laravel::Result<()> {
    let _stripe = stripe();
    app.travel_to("2026-12-01T10:00:00.700Z".parse::<Timestamp>()?);
    let (user, answer) = leaving_subscriber().await?;
    let mut subscription = user.default_subscription().await?.expect("a subscription");
    update!(subscription {
        trial_ends_at: None,
        pause_starts_at: Some(laravel::now().minus(2.days()).timestamp()),
    })
    .await?;

    app.post(step(&answer, "cancel"))
        .acting_as(&user)
        .await
        .assert_redirect_to("/settings/billing");

    let subscription = user.default_subscription().await?.expect("a subscription");
    assert_eq!(subscription.ends_at, Some("2026-12-01T10:00:00Z".parse()?));
    assert!(!subscription.on_grace_period());

    Ok(())
}

/// A schedule the app has no record of would make Stripe refuse a later cancellation.
#[laravel::test(app = with_stripe)]
async fn a_switch_to_monthly_that_cannot_be_written_is_taken_off_in_stripe(_app: Application) -> laravel::Result<()> {
    let user = User::factory().onboarded().subscribed("active").create().await?;
    let mut subscription = user.default_subscription().await?.expect("a subscription");
    // Past 2038, which the column can't hold.
    let schedule = json!({
        "id": "sub_sched_1",
        "phases": [{ "start_date": 1, "end_date": 4_000_000_000_i64, "items": [{ "price": "price_yearly", "quantity": 1 }] }],
    });
    let stripe = http::fake()
        .prevent_stray_requests()
        .with("https://api.stripe.com/v1/subscription_schedules*", schedule);

    let switched = subscriptions::schedule_monthly_switch(&mut subscription, "price_monthly").await;

    assert!(switched.is_err());
    let asked: Vec<String> = stripe.sent().iter().map(|request| request.url().to_owned()).collect();
    assert_eq!(
        asked,
        [
            "https://api.stripe.com/v1/subscription_schedules",
            "https://api.stripe.com/v1/subscription_schedules/sub_sched_1",
            "https://api.stripe.com/v1/subscription_schedules/sub_sched_1/release",
        ]
    );
    let kept = user.default_subscription().await?.expect("a subscription");
    assert!(!kept.has_monthly_switch());

    Ok(())
}
