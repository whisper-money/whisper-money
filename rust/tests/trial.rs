//! What the cross-check of a trial about to end (`trial_parity.rs`) doesn't reach: figures the other
//! backend left in the cache, a reader who has to log in first and a browser that leaves halfway. Stripe
//! is always faked.

use app::models::{Subscription, Transaction, User};
use app::services::upcoming_charge::Charge;
use app::services::{trial_ending_banner, upcoming_charge};
use app::support::cache_store::SerializedValues;
use laravel::config::cache::Cache;
use laravel::http::client as http;
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::time::ToSpan;
use serde_json::json;

use crate::support::stripe_replay::leave_once_written;
use crate::support::{QueryLog, replay};

const EXTENSION: &str = "/settings/billing/extend-trial";

fn with_stripe() -> Application {
    app::testing::configure()
        .with_env("SUBSCRIPTIONS_ENABLED", "true")
        .with_env("STRIPE_SECRET", "sk_test_fake")
        .with_env("STRIPE_API_BASE", "https://api.stripe.com")
        .create()
}

/// A user whose trial started a week ago and ends in three days.
async fn trialing_user() -> laravel::Result<(User, Subscription)> {
    let user = User::factory().onboarded().subscribed("trialing").create().await?;
    let mut subscription = user.default_subscription().await?.expect("a subscription");
    update!(subscription {
        stripe_price: Some("price_yearly".to_owned()),
        trial_ends_at: Some(laravel::now().plus(3.days()).timestamp()),
        created_at: Some(laravel::now().minus(7.days()).timestamp()),
    })
    .await?;

    Ok((user, subscription))
}

/// Both backends serve the same user during the cutover, over the same `cache` table.
#[laravel::test(app = with_stripe)]
async fn the_banner_reads_the_figures_php_cached(app: Application) -> laravel::Result<()> {
    let stripe = http::fake().prevent_stray_requests();
    let (user, subscription) = trialing_user().await?;
    let prefix = laravel::config().section::<Cache>().prefix.clone();
    let cached = |key: String, value: &str| {
        format!("INSERT INTO cache (`key`, value, expiration) VALUES ('{prefix}{key}', '{value}', 2000000000)")
    };
    replay(&json!([
        cached(
            "stripe_lookup_keys_by_price_id".to_owned(),
            r#"a:1:{s:12:"price_yearly";s:23:"whisper_pro_yearly_high";}"#,
        ),
        cached(
            format!("upcoming-charge:{}", subscription.id),
            r#"a:1:{s:7:"invoice";a:2:{s:6:"amount";i:3599;s:8:"currency";s:3:"eur";}}"#,
        ),
        cached(
            format!("trial-progress:{}:{}", user.id, subscription.id),
            r#"a:1:{s:8:"progress";a:2:{s:6:"synced";i:41;s:18:"categorizedPercent";i:66;}}"#,
        ),
    ]))
    .await?;

    app.get("/settings/appearance")
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("trialEndingBanner.threshold", 3)
        .equals(
            "trialEndingBanner.charge",
            json!({ "amount": 3599, "currency": "EUR", "period": "year" }),
        )
        .equals(
            "trialEndingBanner.stats",
            json!({ "synced": 41, "categorizedPercent": 66 }),
        );
    assert!(stripe.sent().is_empty());

    Ok(())
}

/// How often a page counted the movements the banner's figures come from.
async fn times_counted(app: &Application, user: &User) -> usize {
    let queries = QueryLog::start();
    app.get("/settings/appearance").acting_as(user).await.assert_ok();

    queries
        .take()
        .iter()
        .filter(|sql| sql.contains("count(category_id)"))
        .count()
}

#[laravel::test(app = with_stripe)]
async fn a_user_it_does_not_apply_to_costs_no_query_for_it(app: Application) -> laravel::Result<()> {
    let _stripe = http::fake().prevent_stray_requests();
    let paying = User::factory().onboarded().subscribed("active").create().await?;
    create!(Transaction::factory() { user_id: paying.id }).await?;
    let (trialing, _) = trialing_user().await?;

    assert_eq!(times_counted(&app, &paying).await, 0);
    assert_eq!(times_counted(&app, &trialing).await, 1);

    Ok(())
}

#[laravel::test(app = with_stripe)]
async fn a_logged_out_reader_of_the_email_lands_back_on_the_extension(app: Application) {
    app.get(format!("{EXTENSION}?utm_content=extend-trial"))
        .await
        .assert_redirect()
        .assert_session_has(
            "url.intended",
            format!("http://localhost{EXTENSION}?utm_content=extend-trial"),
        );
}

#[laravel::test(app = with_stripe)]
async fn an_extension_is_kept_when_the_browser_leaves_halfway(app: Application) -> laravel::Result<()> {
    let stripe = http::fake().prevent_stray_requests().with(
        "https://api.stripe.com/v1/subscriptions/*",
        json!({ "id": "sub_1", "status": "trialing", "discounts": [] }),
    );
    let (user, mut subscription) = trialing_user().await?;
    let trial_ends_at = subscription.trial_ends_at;
    update!(subscription { ends_at: trial_ends_at }).await?;

    leave_once_written(app.post(EXTENSION).acting_as(&user), &stripe).await;

    for _ in 0..2_000 {
        let subscription = user.default_subscription().await?.expect("a subscription");
        if subscription.ends_at.is_none() {
            assert!(subscription.trial_ends_at > trial_ends_at);
            return Ok(());
        }
    }

    panic!("the extension Stripe took was never written here");
}

/// Stripe hanging must slow one page, not each one opened until a reader waits it out.
#[laravel::test(app = with_stripe)]
async fn the_first_charge_is_kept_when_the_browser_leaves_halfway() -> laravel::Result<()> {
    let stripe = http::fake()
        .prevent_stray_requests()
        .with(
            "https://api.stripe.com/v1/prices*",
            json!({ "data": [{ "id": "price_yearly", "lookup_key": "whisper_pro_yearly_high" }] }),
        )
        .with(
            "https://api.stripe.com/v1/invoices/create_preview",
            http::response().status(500),
        );
    let (mut user, subscription) = trialing_user().await?;
    update!(user {
        stripe_id: Some("cus_mine".to_owned())
    })
    .await?;

    leave_once_written(trial_ending_banner::shown_to(&user), &stripe).await;

    let key = format!("upcoming-charge:{}", subscription.id);
    for _ in 0..2_000 {
        if SerializedValues::database()?.array(&key).await? == Some(json!({ "invoice": null })) {
            return Ok(());
        }
    }

    panic!("the failed preview was never kept");
}

#[laravel::test(app = with_stripe)]
async fn the_next_charge_is_kept_and_a_fresh_one_replaces_it() -> laravel::Result<()> {
    let previewing = |answer: laravel::http::client::FakeResponse| {
        http::fake()
            .prevent_stray_requests()
            .with("https://api.stripe.com/v1/invoices/create_preview", answer)
    };
    let due =
        |amount: i64| http::response().json(json!({ "customer": "cus_mine", "amount_due": amount, "currency": "eur" }));
    let charge = |amount: i64| {
        Some(Charge {
            amount,
            currency: "eur".to_owned(),
        })
    };
    let (mut user, subscription) = trialing_user().await?;
    update!(user {
        stripe_id: Some("cus_mine".to_owned())
    })
    .await?;

    let down = previewing(http::response().status(500));
    assert_eq!(upcoming_charge::of(&user, &subscription).await?, None);
    assert_eq!(upcoming_charge::of(&user, &subscription).await?, None);
    assert_eq!(down.sent().len(), 1, "a failed preview isn't asked again right away");

    let _stripe = previewing(due(5394));
    assert_eq!(upcoming_charge::fresh(&user, &subscription).await?, charge(5394));
    let later = previewing(due(3236));
    assert_eq!(upcoming_charge::of(&user, &subscription).await?, charge(5394));
    assert!(later.sent().is_empty());
    assert_eq!(upcoming_charge::fresh(&user, &subscription).await?, charge(3236));
    assert_eq!(upcoming_charge::of(&user, &subscription).await?, charge(3236));

    let _stripe = previewing(due(0));
    assert_eq!(upcoming_charge::fresh(&user, &subscription).await?, None, "nothing due");

    Ok(())
}
