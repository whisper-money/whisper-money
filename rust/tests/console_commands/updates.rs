//! `email:update` and the job it queues, ported from
//! `tests/Feature/Console/SendUpdateEmailCommandTest.php`, the update half of
//! `tests/Feature/MarketingEmailOptOutTest.php` and the schedule half of
//! `tests/Feature/BlackFriday2026CampaignTest.php`. PHP's tests mail a `test-update` fixture view;
//! here a real one stands in. Stripe is always faked, and refuses any request no test expects: where PHP's tests seed the price
//! ids into the cache, Rust's let the stand-in answer the first lookup, which fills the same cache.

use app::console::{BLACK_FRIDAY_SENDS, MADRID, in_black_friday_year, local_time_matches};
use app::enums::DripEmailType;
use app::jobs::updates::SendUpdateEmailJob;
use app::mail::updates::UpdateEmail;
use app::models::{Subscription, User, UserMailLog, UserSetting};
use app::pricing::{self, LATAM_TIER};
use laravel::http::client as http;
use laravel::http::client::{HttpFake, Request};
use laravel::mail;
use laravel::model::create;
use laravel::queue::{self, QueueFake};
use laravel::testing::prelude::*;
use laravel::time::civil::DateTime;
use laravel::time::tz::TimeZone;
use laravel::time::{Timestamp, ToSpan};
use serde_json::json;

const VIEW: &str = "mcp-launch-aug-2026";

fn with_stripe() -> Application {
    app::testing::configure()
        .with_env("SUBSCRIPTIONS_ENABLED", "true")
        .with_env("STRIPE_SECRET", "sk_test_fake")
        .create()
}

/// `subscribeUser()`: a default subscription; `ends_at` in the future is cancelled but running.
async fn subscribe(user: &User, price: &str, status: &str, ends_at: Option<Timestamp>) -> laravel::Result<()> {
    create!(Subscription {
        user_id: user.id,
        r#type: "default",
        stripe_id: format!("sub_{}", user.id),
        stripe_status: status,
        stripe_price: Some(price.to_owned()),
        ends_at: ends_at,
    })
    .await?;

    Ok(())
}

async fn subscriber(price: &str, status: &str, ends_at: Option<Timestamp>) -> laravel::Result<User> {
    let user = User::factory().create().await?;
    subscribe(&user, price, status, ends_at).await?;

    Ok(user)
}

/// The id the Stripe stand-in gives the price `lookup_key` names.
fn price_id(lookup_key: &str) -> String {
    format!("price_{lookup_key}")
}

/// Stripe, knowing the prices of `tiers` and none other: where PHP's tests seed the price ids into
/// the cache (`cacheTierPriceIds()`), Rust's let Stripe answer, as a cold cache does.
fn stripe_knowing(tiers: &[&str]) -> HttpFake {
    let known: Vec<&str> = tiers.iter().flat_map(|tier| pricing::lookup_keys(tier)).collect();

    http::fake()
        .prevent_stray_requests()
        .with("https://api.stripe.com/v1/prices*", move |request: &Request| {
            let data: Vec<_> = known
                .iter()
                .filter(|key| request.url().contains(&format!("lookup_keys%5B0%5D={key}&")))
                .map(|key| json!({ "id": price_id(key) }))
                .collect();
            json!({ "object": "list", "has_more": false, "data": data })
        })
}

/// `cacheHighTierPriceIds()`: the high tier's prices, and the latam tier's the audiences leave
/// out too.
fn stripe_knowing_every_price() -> HttpFake {
    stripe_knowing(&[pricing::DEFAULT_TIER, pricing::LATAM_TIER])
}

fn pushed_to(queue: &QueueFake, user: &User) -> bool {
    !queue
        .pushed::<SendUpdateEmailJob>()
        .iter()
        .filter(|pushed| pushed.job().user.id == user.id)
        .collect::<Vec<_>>()
        .is_empty()
}

fn in_week() -> Option<Timestamp> {
    Some(laravel::now().timestamp() + (7 * 24).hours())
}

fn yesterday() -> Option<Timestamp> {
    Some(laravel::now().timestamp() - 24.hours())
}

#[laravel::test]
async fn command_dispatches_jobs_for_all_users(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let users = User::factory().count(3).create().await?;

    app.command(&format!("email:update {VIEW} test-2026 --force"))
        .await
        .assert_successful();

    queue.assert_pushed_times::<SendUpdateEmailJob>(3);
    for user in &users {
        queue.assert_pushed_where::<SendUpdateEmailJob>(|pushed| {
            let job = pushed.job();
            pushed.queue() == "emails"
                && job.user.id == user.id
                && job.view_name == VIEW
                && job.email_identifier.starts_with("test-2026_force_")
                && job.subject == "Update from Whisper Money"
        });
    }

    Ok(())
}

#[laravel::test]
async fn command_skips_deleted_users(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let active = User::factory().create().await?;
    create!(User::factory() { deleted_at: Some(laravel::now().timestamp()) }).await?;

    app.command(&format!("email:update {VIEW} test-2026 --force"))
        .await
        .assert_successful();

    queue.assert_pushed_times::<SendUpdateEmailJob>(1);
    assert!(pushed_to(&queue, &active));

    Ok(())
}

#[laravel::test]
async fn command_excludes_demo_account_when_flag_is_set(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let regular = User::factory().create().await?;
    create!(User::factory() { email: "demo@whisper.money" }).await?;

    app.command(&format!("email:update {VIEW} test-2026 --exclude-demo --force"))
        .await
        .assert_successful();

    queue.assert_pushed_times::<SendUpdateEmailJob>(1);
    assert!(pushed_to(&queue, &regular));

    Ok(())
}

#[laravel::test]
async fn command_fails_when_view_does_not_exist(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    User::factory().create().await?;

    app.command("email:update non-existent-view test-2026 --force")
        .await
        .assert_failed()
        .assert_output_contains("View not found: mail.updates.non-existent-view")
        .assert_output_contains("Please create the view at: resources/views/mail/updates/non-existent-view.blade.php");

    queue.assert_nothing_pushed();

    Ok(())
}

#[laravel::test]
async fn command_uses_custom_subject_when_provided(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    User::factory().create().await?;

    app.command(&format!(
        "email:update {VIEW} test-2026 --subject='Custom Subject Here' --force"
    ))
    .await
    .assert_successful();

    queue.assert_pushed_where::<SendUpdateEmailJob>(|pushed| pushed.job().subject == "Custom Subject Here");

    Ok(())
}

#[laravel::test]
async fn command_handles_empty_user_database_gracefully(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();

    app.command(&format!("email:update {VIEW} test-2026 --force"))
        .await
        .assert_successful()
        .assert_output_contains("No users found in the database.");

    queue.assert_nothing_pushed();

    Ok(())
}

fn job_for(user: User, subject: &str, marketing: bool) -> SendUpdateEmailJob {
    SendUpdateEmailJob {
        user,
        view_name: VIEW.to_owned(),
        email_identifier: "test-2026".to_owned(),
        subject: subject.to_owned(),
        marketing,
    }
}

async fn logs_of(user: &User) -> laravel::Result<u64> {
    UserMailLog::query()
        .filter(
            UserMailLog::user_id.eq(user.id)
                & UserMailLog::email_type.eq(DripEmailType::Update)
                & UserMailLog::email_identifier.eq("test-2026"),
        )
        .count()
        .await
}

#[laravel::test]
async fn job_skips_users_who_already_received_the_update(app: Application) -> laravel::Result<()> {
    let fake = mail::fake();
    let user = User::factory().create().await?;
    create!(UserMailLog {
        user_id: user.id,
        email_type: DripEmailType::Update,
        email_identifier: "test-2026",
        sent_at: laravel::now().timestamp(),
    })
    .await?;

    app.job(job_for(user.clone(), "Update from Whisper Money", true))
        .await
        .assert_succeeded();

    assert_eq!(logs_of(&user).await?, 1);
    fake.assert_queued_times::<UpdateEmail>(0);

    Ok(())
}

#[laravel::test]
async fn job_creates_mail_log_entry_after_sending(app: Application) -> laravel::Result<()> {
    let _mail = mail::fake();
    let user = User::factory().create().await?;
    assert_eq!(logs_of(&user).await?, 0);

    app.job(job_for(user.clone(), "Update from Whisper Money", true))
        .await
        .assert_succeeded();

    assert_eq!(logs_of(&user).await?, 1);

    Ok(())
}

#[laravel::test]
async fn job_sends_email_with_correct_view_and_user_data(app: Application) -> laravel::Result<()> {
    let fake = mail::fake();
    let user = create!(User::factory() { name: "John Doe" }).await?;

    app.job(job_for(user.clone(), "Custom Subject", true))
        .await
        .assert_succeeded();

    fake.assert_queued_where::<UpdateEmail>(|queued| {
        let mail = queued.mailable();
        queued.has_to(&user.email)
            && queued.queue() == "emails"
            && mail.user.id == user.id
            && mail.view_name == VIEW
            && mail.email_subject == "Custom Subject"
    });
    assert_eq!(logs_of(&user).await?, 1);

    Ok(())
}

#[laravel::test]
async fn command_requires_confirmation_by_default(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    User::factory().create().await?;

    app.command(&format!("email:update {VIEW} test-2026"))
        .expects_confirmation("About to send 'test-2026' email to 1 user(s). Continue?", false)
        .await
        .assert_successful()
        .assert_output_contains("Cancelled.");

    queue.assert_nothing_pushed();

    Ok(())
}

#[laravel::test]
async fn command_skips_confirmation_with_force_flag(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    User::factory().create().await?;

    app.command(&format!("email:update {VIEW} test-2026 --force"))
        .await
        .assert_successful()
        .assert_output_missing("Continue?");

    queue.assert_pushed_times::<SendUpdateEmailJob>(1);

    Ok(())
}

#[laravel::test]
async fn command_queues_a_large_batch_for_today_by_default(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    User::factory().count(150).create().await?;

    app.command(&format!("email:update {VIEW} test-2026 --force"))
        .await
        .assert_successful()
        .assert_output_missing("Emails will be sent over");

    let pushed = queue.pushed::<SendUpdateEmailJob>();
    assert_eq!(pushed.len(), 150);
    assert!(pushed.iter().all(|pushed| pushed.delay() == 0.seconds()));

    Ok(())
}

#[laravel::test]
async fn per_day_option_decides_how_many_emails_go_out_each_day(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    User::factory().count(5).create().await?;

    app.command(&format!("email:update {VIEW} test-2026 --per-day=2 --force"))
        .await
        .assert_successful()
        .assert_output_contains("Emails will be sent over 3 day(s) (2 emails per day)");

    let pushed = queue.pushed::<SendUpdateEmailJob>();
    let on_day = |day: i64| {
        pushed
            .iter()
            .filter(|pushed| pushed.delay() == (day * 24).hours())
            .count()
    };
    assert_eq!(pushed.len(), 5);
    assert_eq!((on_day(0), on_day(1), on_day(2)), (2, 2, 1));

    Ok(())
}

#[laravel::test(app = with_stripe)]
async fn audience_unsubscribed_leaves_out_subscribers_and_users_on_a_trial(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let _stripe = stripe_knowing_every_price();
    let unsubscribed = User::factory().create().await?;
    let ended = subscriber("price_low", "canceled", yesterday()).await?;
    let on_trial = create!(User::factory() { trial_ends_at: in_week() }).await?;
    let subscribed = subscriber("price_low", "active", None).await?;
    let past_due = subscriber("price_low", "past_due", None).await?;
    // Cancelled but still running: the cancelling-low-price email is the one that fits them.
    let cancelling = subscriber("price_low", "active", in_week()).await?;

    app.command(&format!(
        "email:update {VIEW} test-2026 --audience=unsubscribed --force"
    ))
    .await
    .assert_successful();

    queue.assert_pushed_times::<SendUpdateEmailJob>(2);
    assert!(pushed_to(&queue, &unsubscribed) && pushed_to(&queue, &ended));
    for user in [&on_trial, &subscribed, &past_due, &cancelling] {
        assert!(!pushed_to(&queue, user));
    }

    Ok(())
}

#[laravel::test]
async fn audience_unsubscribed_refuses_to_send_while_subscriptions_are_disabled(
    app: Application,
) -> laravel::Result<()> {
    let queue = queue::fake();
    subscriber("price_low", "active", None).await?;

    app.command(&format!(
        "email:update {VIEW} test-2026 --audience=unsubscribed --force"
    ))
    .await
    .assert_failed()
    .assert_output_contains("Subscriptions are disabled, so every user reads as unsubscribed. Refusing to send.");

    queue.assert_nothing_pushed();

    Ok(())
}

#[laravel::test(app = with_stripe)]
async fn audience_cancelling_low_price_only_mails_cancelling_users_still_on_the_old_price(
    app: Application,
) -> laravel::Result<()> {
    let queue = queue::fake();
    let _stripe = stripe_knowing_every_price();
    let high_monthly = price_id("whisper_pro_monthly_high");
    let cancelling_on_low_price = subscriber("price_low", "active", in_week()).await?;
    let cancelling_on_trial =
        subscriber("price_low", "trialing", Some(laravel::now().timestamp() + 72.hours())).await?;
    let cancelling_on_high_price = subscriber(&high_monthly, "active", in_week()).await?;
    let already_ended = subscriber("price_low", "canceled", yesterday()).await?;
    let still_subscribed = subscriber("price_low", "active", None).await?;
    let never_subscribed = User::factory().create().await?;

    app.command(&format!(
        "email:update {VIEW} test-2026 --audience=cancelling-low-price --force"
    ))
    .await
    .assert_successful();

    queue.assert_pushed_times::<SendUpdateEmailJob>(2);
    assert!(pushed_to(&queue, &cancelling_on_low_price) && pushed_to(&queue, &cancelling_on_trial));
    for user in [
        &cancelling_on_high_price,
        &already_ended,
        &still_subscribed,
        &never_subscribed,
    ] {
        assert!(!pushed_to(&queue, user));
    }

    Ok(())
}

#[laravel::test(app = with_stripe)]
async fn an_audience_refuses_to_send_when_a_high_tier_price_cannot_be_resolved(
    app: Application,
) -> laravel::Result<()> {
    // Without the high price ids to leave out, the cohort already on the high price would be
    // mailed about an increase that doesn't apply to them.
    let stripe = http::fake().prevent_stray_requests().with(
        "https://api.stripe.com/v1/prices*",
        json!({ "object": "list", "data": [] }),
    );
    subscriber("price_low", "active", in_week()).await?;

    for audience in ["unsubscribed", "active-low-price", "cancelling-low-price"] {
        let queue = queue::fake();
        app.command(&format!("email:update {VIEW} test-2026 --audience={audience} --force"))
            .await
            .assert_failed()
            .assert_output_contains(
                "Could not resolve every high-tier Stripe price from its lookup key (whisper_pro_monthly_high, whisper_pro_yearly_high). Refusing to send.",
            );
        queue.assert_nothing_pushed();
    }
    assert!(
        stripe
            .sent()
            .iter()
            .all(|request| request.has_header("Authorization", "Bearer sk_test_fake"))
    );

    Ok(())
}

#[laravel::test(app = with_stripe)]
async fn audience_active_low_price_only_mails_live_subscriptions_on_the_old_price(
    app: Application,
) -> laravel::Result<()> {
    let queue = queue::fake();
    let _stripe = stripe_knowing_every_price();
    let high_monthly = price_id("whisper_pro_monthly_high");
    let monthly = subscriber("price_low", "active", None).await?;
    let on_trial = subscriber("price_low", "trialing", None).await?;
    let past_due = subscriber("price_low", "past_due", None).await?;
    let on_high_price = subscriber(&high_monthly, "active", None).await?;
    let cancelling = subscriber("price_low", "active", in_week()).await?;
    let ended = subscriber("price_low", "canceled", yesterday()).await?;
    let never_subscribed = User::factory().create().await?;

    app.command(&format!(
        "email:update {VIEW} test-2026 --audience=active-low-price --force"
    ))
    .await
    .assert_successful();

    queue.assert_pushed_times::<SendUpdateEmailJob>(3);
    for user in [&monthly, &on_trial, &past_due] {
        assert!(pushed_to(&queue, user));
    }
    for user in [&on_high_price, &cancelling, &ended, &never_subscribed] {
        assert!(!pushed_to(&queue, user));
    }

    Ok(())
}

#[laravel::test(app = with_stripe)]
async fn nobody_who_has_been_on_the_high_price_is_in_any_price_increase_audience(
    app: Application,
) -> laravel::Result<()> {
    let _stripe = stripe_knowing_every_price();
    let high_monthly = price_id("whisper_pro_monthly_high");
    let live = subscriber(&high_monthly, "active", None).await?;
    let cancelling = subscriber(&high_monthly, "active", in_week()).await?;
    let ended = subscriber(&high_monthly, "canceled", yesterday()).await?;

    for audience in ["unsubscribed", "active-low-price", "cancelling-low-price"] {
        let queue = queue::fake();
        app.command(&format!("email:update {VIEW} test-2026 --audience={audience} --force"))
            .await
            .assert_successful();
        for user in [&live, &cancelling, &ended] {
            assert!(!pushed_to(&queue, user), "{audience} mailed a high-price subscriber");
        }
    }

    Ok(())
}

#[laravel::test(app = with_stripe)]
async fn nobody_paying_the_regional_latam_price_is_in_any_price_increase_audience(
    app: Application,
) -> laravel::Result<()> {
    let _stripe = stripe_knowing_every_price();
    let latam_monthly = price_id("whisper_pro_latam_monthly");
    let live = subscriber(&latam_monthly, "active", None).await?;
    let cancelling = subscriber(&latam_monthly, "active", in_week()).await?;
    let ended = subscriber(&latam_monthly, "canceled", yesterday()).await?;

    for audience in ["unsubscribed", "active-low-price", "cancelling-low-price"] {
        let queue = queue::fake();
        app.command(&format!("email:update {VIEW} test-2026 --audience={audience} --force"))
            .await
            .assert_successful();
        for user in [&live, &cancelling, &ended] {
            assert!(!pushed_to(&queue, user), "{audience} mailed a latam subscriber");
        }
    }

    Ok(())
}

#[laravel::test(app = with_stripe)]
async fn latam_prices_not_yet_created_in_stripe_do_not_stop_a_send(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    // Nobody can be subscribed to a price that doesn't exist yet.
    let stripe = stripe_knowing(&[pricing::DEFAULT_TIER]);
    let on_low_price = subscriber("price_low", "active", None).await?;

    app.command(&format!(
        "email:update {VIEW} test-2026 --audience=active-low-price --force"
    ))
    .await
    .assert_successful();

    assert!(pushed_to(&queue, &on_low_price));
    stripe.assert_sent_count(4);

    Ok(())
}

/// The row PHP's `database` cache store keeps for `key`: its value and expiry.
async fn cached_row(key: &str) -> laravel::Result<Option<(String, i64)>> {
    let prefix = laravel::config()
        .section::<laravel::config::cache::Cache>()
        .prefix
        .clone();
    laravel::db::table("cache")
        .filter(laravel::db::col("key").eq(format!("{prefix}{key}")))
        .select(["value", "expiration"])
        .first()
        .await
}

/// `Cache::put()` as PHP's `database` store writes it: the value `serialize()`d.
async fn cache_as_php(key: &str, serialized: &str) -> laravel::Result<()> {
    let prefix = laravel::config()
        .section::<laravel::config::cache::Cache>()
        .prefix
        .clone();
    laravel::db::table("cache")
        .insert(laravel::db::values! {
            key: format!("{prefix}{key}"),
            value: serialized,
            expiration: laravel::now().timestamp().as_second() + 3600,
        })
        .await?;

    Ok(())
}

#[laravel::test(app = with_stripe)]
async fn it_caches_the_price_ids_for_an_hour_as_php_serializes_them(app: Application) -> laravel::Result<()> {
    let stripe = stripe_knowing_every_price();
    let on_high_price = subscriber(&price_id("whisper_pro_yearly_high"), "active", None).await?;

    for _ in 0..2 {
        let queue = queue::fake();
        app.command(&format!(
            "email:update {VIEW} test-2026 --audience=active-low-price --force"
        ))
        .await
        .assert_successful()
        .assert_output_contains("No users found in the database.");
        assert!(!pushed_to(&queue, &on_high_price));
    }
    // The high tier's two keys and the latam tier's two, once: the second send reads the cache.
    stripe.assert_sent_count(4);
    assert!(stripe.sent().iter().all(|request| {
        request.has_header("Authorization", "Bearer sk_test_fake") && request.url().ends_with("&limit=1")
    }));
    let (value, expiration) = cached_row("stripe_price_id:whisper_pro_monthly_high")
        .await?
        .expect("the price id is cached");
    assert_eq!(value, r#"s:30:"price_whisper_pro_monthly_high";"#);
    assert!((expiration - laravel::now().timestamp().as_second() - 3600).abs() <= 5);

    Ok(())
}

#[laravel::test(app = with_stripe)]
async fn it_reads_the_price_ids_php_cached_without_asking_stripe(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let stripe = stripe_knowing(&[]);
    for tier in [pricing::DEFAULT_TIER, LATAM_TIER] {
        for key in pricing::lookup_keys(tier) {
            let id = price_id(key);
            cache_as_php(&format!("stripe_price_id:{key}"), &format!("s:{}:\"{id}\";", id.len())).await?;
        }
    }
    let on_high_price = subscriber(&price_id("whisper_pro_monthly_high"), "active", None).await?;
    let on_low_price = subscriber("price_low", "active", None).await?;

    app.command(&format!(
        "email:update {VIEW} test-2026 --audience=active-low-price --force"
    ))
    .await
    .assert_successful();

    stripe.assert_sent_count(0);
    assert!(pushed_to(&queue, &on_low_price));
    assert!(!pushed_to(&queue, &on_high_price));

    Ok(())
}

#[laravel::test(app = with_stripe)]
async fn a_price_stripe_lacks_is_cached_as_null_and_asked_for_again(app: Application) -> laravel::Result<()> {
    let stripe = stripe_knowing(&[pricing::DEFAULT_TIER]);
    subscriber("price_low", "active", None).await?;

    for _ in 0..2 {
        let _queue = queue::fake();
        app.command(&format!(
            "email:update {VIEW} test-2026 --audience=active-low-price --force"
        ))
        .await
        .assert_successful();
    }
    // Four lookups on the first send; on the second, only the latam keys PHP's `null` left a miss.
    stripe.assert_sent_count(6);
    let latam = pricing::lookup_keys(LATAM_TIER)[0];
    assert_eq!(
        cached_row(&format!("stripe_price_id:{latam}"))
            .await?
            .map(|(value, _)| value)
            .as_deref(),
        Some("N;")
    );

    Ok(())
}

#[laravel::test(app = with_stripe)]
async fn a_stripe_error_stops_the_send(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let _stripe = http::fake().prevent_stray_requests().with(
        "https://api.stripe.com/v1/prices*",
        http::response()
            .status(401)
            .json(json!({ "error": { "message": "Invalid API Key provided: sk_test_****fake" } })),
    );
    subscriber("price_low", "active", None).await?;

    app.command(&format!(
        "email:update {VIEW} test-2026 --audience=active-low-price --force"
    ))
    .await
    .assert_failed();

    queue.assert_nothing_pushed();

    Ok(())
}

#[laravel::test]
async fn command_fails_on_an_unknown_audience(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    User::factory().create().await?;

    app.command(&format!(
        "email:update {VIEW} test-2026 --audience=everyone-i-like --force"
    ))
    .await
    .assert_failed()
    .assert_output_contains(
        "Unknown --audience 'everyone-i-like'. Use all, unsubscribed, active-low-price or cancelling-low-price.",
    );

    queue.assert_nothing_pushed();

    Ok(())
}

/// `userWithoutMarketing()`: "Product news and offers" switched off.
async fn user_without_marketing() -> laravel::Result<User> {
    let user = User::factory().create().await?;
    create!(UserSetting::factory() { user_id: user.id, notify_marketing: false }).await?;

    Ok(user)
}

#[laravel::test]
async fn it_sends_no_update_campaign_once_the_category_is_off(app: Application) -> laravel::Result<()> {
    let fake = mail::fake();

    app.job(job_for(
        user_without_marketing().await?,
        "Update from Whisper Money",
        true,
    ))
    .await
    .assert_succeeded();

    fake.assert_queued_times::<UpdateEmail>(0);

    Ok(())
}

#[laravel::test]
async fn it_still_sends_an_operational_update_once_the_category_is_off(app: Application) -> laravel::Result<()> {
    let fake = mail::fake();

    app.job(job_for(
        user_without_marketing().await?,
        "Update from Whisper Money",
        false,
    ))
    .await
    .assert_succeeded();

    fake.assert_queued::<UpdateEmail>();

    Ok(())
}

#[laravel::test]
async fn it_queues_a_campaign_as_marketing_unless_told_it_is_operational(app: Application) -> laravel::Result<()> {
    User::factory().create().await?;

    for (options, marketing) in [("", true), (" --operational", false)] {
        let queue = queue::fake();
        app.command(&format!("email:update {VIEW}{options} --force"))
            .await
            .assert_successful();
        queue.assert_pushed_where::<SendUpdateEmailJob>(|pushed| pushed.job().marketing == marketing);
    }

    Ok(())
}

/// Whether `expression`, and the 2026 pin, let an entry run at `madrid`, a Madrid wall time.
fn runs_at(expression: &str, madrid: &str) -> bool {
    let local = madrid.parse::<DateTime>().expect("a wall time");
    let at = local
        .to_zoned_datetime(TimeZone::get(MADRID).expect("Madrid"))
        .expect("a Madrid time")
        .timestamp();
    let fields: Vec<String> = expression.split_whitespace().map(str::to_owned).collect();

    local_time_matches(&fields, local) && in_black_friday_year(at)
}

#[test]
fn it_is_scheduled_once_at_09_00_madrid_on_its_own_day_of_2026() {
    let sends = [
        (
            "'black-friday-2026'",
            "40% off Whisper Money until 1 December",
            "2026-11-27T09:00:00",
        ),
        (
            "'black-friday-last-day-2026'",
            "Last day: 40% off ends tonight",
            "2026-12-01T09:00:00",
        ),
    ];
    for ((line, expression), (view, subject, sends_at)) in BLACK_FRIDAY_SENDS.into_iter().zip(sends) {
        assert!(line.starts_with(&format!("email:update {view} ")));
        assert!(line.contains(&format!("--subject='{subject}'")));
        assert!(line.contains("--audience='unsubscribed'") && line.contains("--exclude-demo"));
        assert!(line.contains("--no-interaction"));
        assert!(!line.contains("--force") && !line.contains("--operational"));

        let (date, time) = sends_at.split_once('T').expect("a date and a time");
        assert!(runs_at(expression, sends_at));
        assert!(!runs_at(expression, &format!("{date}T08:00:00")), "an hour early");
        let next_day = if date == "2026-11-27" {
            "2026-11-28"
        } else {
            "2026-12-02"
        };
        assert!(!runs_at(expression, &format!("{next_day}T{time}")), "the day after");
        let next_year = date.replacen("2026", "2027", 1);
        assert!(!runs_at(expression, &format!("{next_year}T{time}")), "a year later");
    }
}

/// `it('mails free users who kept offers on, and nobody else, when the schedule runs it')`, for one
/// of the two sends: exactly the line the scheduler runs, so a misspelt option fails here, twice,
/// as a retried schedule would.
async fn mails_free_users_who_kept_offers_on_and_nobody_else(app: &Application, line: &str) -> laravel::Result<()> {
    let fake = mail::fake();
    let _stripe = stripe_knowing_every_price();
    let free = create!(User::factory() { locale: Some("es".to_owned()) }).await?;
    let opted_out = user_without_marketing().await?;
    let demo = create!(User::factory() { email: "demo@whisper.money" }).await?;
    let subscribed = subscriber("price_whatever", "active", None).await?;

    app.command(line).await.assert_successful();
    app.command(line).await.assert_successful();

    let view = line.split('\'').nth(1).expect("the view");
    fake.assert_queued_times::<UpdateEmail>(1);
    fake.assert_queued_where::<UpdateEmail>(|queued| {
        queued.has_to(&free.email) && queued.mailable().view_name == view && queued.mailable().marketing
    });
    for user in [&opted_out, &demo, &subscribed] {
        assert!(
            fake.queued::<UpdateEmail>()
                .iter()
                .all(|queued| !queued.has_to(&user.email))
        );
    }

    Ok(())
}

#[laravel::test(app = with_stripe)]
async fn the_launch_mails_free_users_who_kept_offers_on_and_nobody_else(app: Application) -> laravel::Result<()> {
    mails_free_users_who_kept_offers_on_and_nobody_else(&app, BLACK_FRIDAY_SENDS[0].0).await
}

#[laravel::test(app = with_stripe)]
async fn the_last_day_mails_free_users_who_kept_offers_on_and_nobody_else(app: Application) -> laravel::Result<()> {
    mails_free_users_who_kept_offers_on_and_nobody_else(&app, BLACK_FRIDAY_SENDS[1].0).await
}

#[laravel::test(app = with_stripe)]
async fn it_leaves_out_of_the_last_day_email_whoever_subscribed_after_the_launch_email(
    app: Application,
) -> laravel::Result<()> {
    let fake = mail::fake();
    let _stripe = stripe_knowing_every_price();
    let [(launch, _), (last_day, _)] = BLACK_FRIDAY_SENDS;
    let converted = User::factory().create().await?;
    let still_free = User::factory().create().await?;

    app.command(launch).await.assert_successful();
    subscribe(&converted, "price_yearly", "active", None).await?;
    app.command(last_day).await.assert_successful();

    let sent = |user: &User, view: &str| {
        fake.queued::<UpdateEmail>()
            .iter()
            .any(|queued| queued.has_to(&user.email) && queued.mailable().view_name == view)
    };
    assert!(sent(&converted, "black-friday-2026"));
    assert!(!sent(&converted, "black-friday-last-day-2026"));
    assert!(sent(&still_free, "black-friday-last-day-2026"));

    Ok(())
}
