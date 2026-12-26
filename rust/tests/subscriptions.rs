//! Cashier's `subscriptions` with the pause window, `App\Models\FailedInvoice`, and the
//! `subscribed` and `formerSubscriber` user factory states.

use app::models::{FailedInvoice, Subscription, SubscriptionItem, User};
use app::services::subscription_funnel;
use laravel::model::create;
use laravel::testing::prelude::*;
use laravel::time::{SignedDuration, Timestamp};

fn at(text: &str) -> Timestamp {
    text.parse().unwrap()
}

#[laravel::test]
async fn the_model_reads_the_pause_window(_app: Application) -> laravel::Result<()> {
    let user = User::factory().subscribed("active").create().await?;
    let base = Subscription::query()
        .filter(Subscription::user_id.eq(user.id))
        .first()
        .await?
        .unwrap();
    let with_pause = |starts: Option<Timestamp>, resumes: Option<Timestamp>| {
        let mut subscription = base.clone();
        subscription.pause_starts_at = starts;
        subscription.pause_resumes_at = resumes;
        subscription
    };
    let now = laravel::now().timestamp();
    let day = SignedDuration::from_hours(24);

    assert!(!base.has_pause());

    let paused = with_pause(Some(now - day), Some(now + day));
    assert!(paused.is_paused() && !paused.has_scheduled_pause() && paused.has_pause());

    let scheduled = with_pause(Some(now + day), Some(now + day * 30));
    assert!(!scheduled.is_paused() && scheduled.has_scheduled_pause() && scheduled.has_pause());

    assert!(with_pause(Some(now - day), None).is_paused());
    assert!(!with_pause(Some(now - day * 30), Some(now - day)).has_pause());

    Ok(())
}

#[test]
fn a_pause_ends_on_the_billing_anchors_day_and_time() {
    let renewal = Subscription::renewal_after(at("2026-02-28T09:30:00Z"), 1, Some(at("2026-01-31T14:15:20Z")));
    assert_eq!(renewal, at("2026-03-31T14:15:20Z"));

    let shorter_month = Subscription::renewal_after(at("2026-01-31T08:00:00Z"), 1, None);
    assert_eq!(shorter_month, at("2026-02-28T08:00:00Z"));

    let three_months = Subscription::renewal_after(at("2026-11-15T10:00:00Z"), 3, None);
    assert_eq!(three_months, at("2027-02-15T10:00:00Z"));

    assert_eq!(
        Subscription::stripe_resumes_at(at("2026-03-31T14:15:20Z")),
        at("2026-03-31T13:15:20Z")
    );
}

#[laravel::test]
async fn subscription_statuses_follow_cashier_with_past_due_kept_active(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let now = laravel::now().timestamp();
    let day = SignedDuration::from_hours(24);

    let active = User::factory().subscribed("active").create().await?;
    let past_due = User::factory().subscribed("past_due").create().await?;
    let incomplete = User::factory().subscribed("incomplete").create().await?;
    let former = User::factory().former_subscriber().create().await?;
    let on_grace = User::factory().subscribed("active").create().await?;
    Subscription::query()
        .filter(Subscription::user_id.eq(on_grace.id))
        .update_values(laravel::db::values! { ends_at: now + day })
        .await?;

    let of = |user: &User| {
        let id = user.id;
        async move { Subscription::query().filter(Subscription::user_id.eq(id)).first().await }
    };

    let active_row = of(&active).await?.unwrap();
    assert_eq!(
        (active_row.r#type.as_str(), active_row.stripe_price.as_deref()),
        ("default", Some("price_factory"))
    );
    assert!(active_row.stripe_id.starts_with("sub_factory_"));
    assert!(active_row.is_active() && active_row.is_valid() && active_row.is_recurring());
    assert!(of(&past_due).await?.unwrap().is_active());
    assert!(!of(&incomplete).await?.unwrap().is_active());

    let former_row = of(&former).await?.unwrap();
    assert_eq!(former_row.stripe_status, "canceled");
    assert!(former_row.is_canceled() && former_row.has_ended() && !former_row.is_valid());

    let grace_row = of(&on_grace).await?.unwrap();
    assert!(grace_row.on_grace_period() && grace_row.is_active() && !grace_row.has_ended());

    let mut active_users: Vec<_> = Subscription::query()
        .filter(Subscription::active())
        .pluck(Subscription::user_id)
        .await?;
    active_users.sort();
    let mut expected = vec![active.id, past_due.id, on_grace.id];
    expected.sort();
    assert_eq!(active_users, expected);

    Ok(())
}

#[laravel::test]
async fn subscriptions_serialize_as_cashiers_model_does(_app: Application) -> laravel::Result<()> {
    let user = User::factory().subscribed("active").create().await?;
    let mut subscription = Subscription::query()
        .filter(Subscription::user_id.eq(user.id))
        .first()
        .await?
        .unwrap();
    create!(SubscriptionItem {
        subscription: &subscription,
        stripe_id: "si_1",
        stripe_product: "prod_1",
        stripe_price: "price_factory",
        quantity: 1,
    })
    .await?;
    laravel::db::table("subscriptions")
        .filter(laravel::db::col("id").eq(subscription.id))
        .update(laravel::db::values! { refunded_at: "2026-12-09 10:00:00" })
        .await?;
    subscription.refresh().await?;
    subscription.load(Subscription::items).await?;

    let json = serde_json::to_value(&subscription)?;
    assert_eq!(json["type"], "default");
    assert_eq!(json["refunded_at"], "2026-12-09 10:00:00");
    assert_eq!(json["items"][0]["stripe_id"], "si_1");
    assert_eq!(json["items"][0]["quantity"], 1);

    Ok(())
}

#[laravel::test]
async fn failed_invoices_are_open_until_resolved(_app: Application) -> laravel::Result<()> {
    let user = User::factory().subscribed("past_due").create().await?;
    let subscription = Subscription::query()
        .filter(Subscription::user_id.eq(user.id))
        .first()
        .await?
        .unwrap();

    let mut open = FailedInvoice::factory()
        .for_(FailedInvoice::user, &user)
        .create()
        .await?;
    laravel::model::update!(open {
        stripe_subscription_id: subscription.stripe_id.clone()
    })
    .await?;
    let awaiting = FailedInvoice::factory()
        .awaiting_confirmation("pi_123")
        .create()
        .await?;
    let resolved = FailedInvoice::factory().resolved().create().await?;

    assert!(open.is_open() && !resolved.is_open());
    assert_eq!(
        (open.amount_due, open.currency.as_str(), open.attempt_count),
        (599, "eur", 1)
    );

    let mut open_ids: Vec<_> = FailedInvoice::query()
        .filter(FailedInvoice::open())
        .pluck(FailedInvoice::id)
        .await?;
    open_ids.sort();
    let mut expected = vec![open.id, awaiting.id];
    expected.sort();
    assert_eq!(open_ids, expected);

    let confirming: Vec<_> = FailedInvoice::query()
        .filter(FailedInvoice::awaiting_confirmation())
        .pluck(FailedInvoice::payment_intent_id)
        .await?;
    assert_eq!(confirming, [Some("pi_123".to_owned())]);

    open.load(FailedInvoice::subscription).await?;
    assert_eq!(open.subscription.id, subscription.id);

    Ok(())
}

/// How many signed up and how many subscribed, over the funnel's weeks.
async fn funnel_totals() -> laravel::Result<(i64, i64)> {
    let weeks = subscription_funnel::collect(None).await?.weeks;

    Ok((
        weeks.iter().map(|week| week.registered).sum(),
        weeks.iter().map(|week| week.subscribed).sum(),
    ))
}

#[laravel::test]
async fn the_funnel_leaves_the_seeded_subscriptions_out(app: Application) -> laravel::Result<()> {
    app.travel_to(at("2026-10-15T12:00:00Z"));
    let signed_up = at("2026-10-13T12:00:00Z");
    for email in ["prensa@whisper.money", "demo@whisper.money"] {
        create!(User::factory().subscribed("active") { email, created_at: signed_up }).await?;
    }

    assert_eq!(funnel_totals().await?, (0, 0));

    // Anybody else who signed up and subscribed that week counts.
    create!(User::factory().subscribed("active") { created_at: signed_up }).await?;
    assert_eq!(funnel_totals().await?, (1, 1));

    Ok(())
}
