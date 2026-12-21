//! `stats:stuck-cohort-report` against PHP's, replaying `fixtures/stuck-cohort-by-php.json`: the
//! same population, snapshots, moment, webhooks and option must print the same lines, post the
//! same request to the faked Discord and leave the same snapshots. Then PHP's
//! `SendStuckCohortReportCommandTest`, which calls the collector and the command in process.

// The replay sets config through the test hooks, which CI builds the tests with.
#![cfg_attr(not(feature = "test-hooks"), allow(dead_code, unused_imports))]

use std::str::FromStr;

use app::models::{BankingConnection, StuckCohortSnapshot, Subscription, User};
use app::services::stuck_cohort_report;
use laravel::db;
use laravel::http::client as http;
use laravel::model::{create, update};
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::Date;
use serde::Deserialize;
use serde_json::{Value, json};

const DISCORD: &str = "discord.test/*";

#[derive(Deserialize)]
struct Case {
    now: String,
    population: Vec<Person>,
    snapshots: Vec<Snapshot>,
    webhooks: Value,
    no_discord: bool,
    exit: u8,
    output: String,
    sent: Vec<Sent>,
    after: Vec<Value>,
}

#[derive(Deserialize)]
struct Person {
    onboarded: bool,
    /// Whether the user is soft-deleted.
    deleted: bool,
    /// One per connection: whether it is deleted.
    connections: Vec<bool>,
    subscriptions: Vec<SubscriptionSpec>,
}

#[derive(Deserialize)]
struct SubscriptionSpec {
    stripe_status: String,
    ends_at: Option<String>,
}

#[derive(Deserialize)]
struct Snapshot {
    date: String,
    onboarded_count: u32,
    stuck_count: u32,
    stuck_pct: f64,
}

#[derive(Deserialize, Debug, PartialEq)]
struct Sent {
    url: String,
    body: Value,
}

#[cfg(feature = "test-hooks")]
fn app_with_config_overrides() -> Application {
    app::test_hooks::create(app::testing::configure()).expect("the application starts")
}

/// A `Y-m-d H:i:s` moment in UTC, as PHP's `toDateTimeString()` wrote it.
fn moment(text: &str) -> Timestamp {
    format!("{}Z", text.replace(' ', "T")).parse().expect("a moment")
}

async fn wipe() -> laravel::Result<()> {
    for table in [
        "subscriptions",
        "banking_connections",
        "stuck_cohort_snapshots",
        "users",
    ] {
        db::default_connection()?
            .query(db::AssertSqlSafe(format!("delete from {table}")))
            .unprepared()
            .await?;
    }

    Ok(())
}

async fn build(population: &[Person], at: Timestamp) -> laravel::Result<()> {
    for person in population {
        let user = if person.onboarded {
            User::factory().onboarded().create().await?
        } else {
            User::factory().not_onboarded().create().await?
        };
        if person.deleted {
            let mut user = user.clone();
            update!(user { deleted_at: Some(at) }).await?;
        }
        for &deleted in &person.connections {
            let mut connection = create!(BankingConnection::factory() { user_id: user.id }).await?;
            if deleted {
                update!(connection { deleted_at: Some(at) }).await?;
            }
        }
        for subscription in &person.subscriptions {
            subscribe(
                &user,
                &subscription.stripe_status,
                subscription.ends_at.as_deref().map(moment),
            )
            .await?;
        }
    }

    Ok(())
}

async fn subscribe(user: &User, status: &str, ends_at: Option<Timestamp>) -> laravel::Result<()> {
    create!(Subscription {
        user_id: user.id,
        r#type: "default",
        stripe_id: format!("sub_{}", laravel::str::random(12)),
        stripe_status: status,
        stripe_price: Some("price_test".to_owned()),
        ends_at: ends_at,
    })
    .await?;

    Ok(())
}

async fn snapshot(date: Date, onboarded_count: u32, stuck_count: u32, stuck_pct: f64) -> laravel::Result<()> {
    create!(StuckCohortSnapshot {
        date: date,
        onboarded_count: onboarded_count,
        stuck_count: stuck_count,
        stuck_pct: Decimal::from_str(&stuck_pct.to_string())?,
    })
    .await?;

    Ok(())
}

/// The snapshots as the fixture holds them, in date order.
async fn snapshots() -> laravel::Result<Vec<Value>> {
    Ok(StuckCohortSnapshot::query()
        .order_by(StuckCohortSnapshot::date)
        .get()
        .await?
        .into_iter()
        .map(|snapshot| {
            json!({
                "date": snapshot.date.to_string(),
                "onboarded_count": snapshot.onboarded_count,
                "stuck_count": snapshot.stuck_count,
                "stuck_pct": format!("{:.2}", snapshot.stuck_pct),
            })
        })
        .collect())
}

#[cfg(feature = "test-hooks")]
#[laravel::test(app = app_with_config_overrides)]
async fn the_report_matches_php_over_random_populations(app: Application) -> laravel::Result<()> {
    let cases: Vec<Case> =
        serde_json::from_str(include_str!("../fixtures/stuck-cohort-by-php.json")).expect("the fixture parses");
    let state = laravel::resolve::<app::test_hooks::TestState>().await?;

    for (index, case) in cases.iter().enumerate() {
        let context = format!("case {index} at {}", case.now);
        wipe().await?;
        let now = moment(&case.now);
        app.travel_to(now);
        build(&case.population, now).await?;
        for row in &case.snapshots {
            snapshot(row.date.parse()?, row.onboarded_count, row.stuck_count, row.stuck_pct).await?;
        }
        state.set_config(serde_json::from_value(json!({
            "services.discord.ai_cohort_webhook_url": case.webhooks["ai"],
            "services.discord.webhook_url": case.webhooks["default"],
        }))?);
        let discord = http::fake().with(DISCORD, http::response().status(204));

        let command = if case.no_discord {
            "stats:stuck-cohort-report --no-discord"
        } else {
            "stats:stuck-cohort-report"
        };
        let result = app.command(command).await;
        result.assert_exit_code(case.exit);
        assert_eq!(result.output(), case.output, "{context}: the output");

        let sent: Vec<Sent> = discord
            .sent()
            .iter()
            .map(|request| Sent {
                url: request.url().to_owned(),
                body: request.data(),
            })
            .collect();
        assert_eq!(sent, case.sent, "{context}: what Discord got");
        assert_eq!(snapshots().await?, case.after, "{context}: the snapshots");
    }

    wipe().await
}

/// `stuckUser()`: onboarded, banked, unsubscribed.
async fn stuck_user() -> laravel::Result<User> {
    let user = User::factory().onboarded().create().await?;
    create!(BankingConnection::factory() { user_id: user.id }).await?;

    Ok(user)
}

/// `subscribedUser()`: onboarded and banked, with a subscription in `status`.
async fn subscribed_user(status: &str, ends_at: Option<Timestamp>) -> laravel::Result<User> {
    let user = stuck_user().await?;
    subscribe(&user, status, ends_at).await?;

    Ok(user)
}

/// A fixed midday, so a test reading `today()` can't straddle midnight.
fn noon() -> Timestamp {
    moment("2026-06-17 12:00:00")
}

fn today() -> Date {
    laravel::now()
        .timestamp()
        .to_zoned_datetime(laravel::time::tz::TimeZone::UTC)
        .date()
}

fn days_from_now(days: i64) -> Timestamp {
    laravel::now().timestamp() + laravel::time::SignedDuration::from_hours(24 * days)
}

#[laravel::test]
async fn onboarded_banked_users_without_a_valid_subscription_are_stuck(_app: Application) -> laravel::Result<()> {
    for _ in 0..3 {
        stuck_user().await?;
    }
    for status in ["active", "trialing", "past_due"] {
        subscribed_user(status, None).await?;
    }
    subscribed_user("canceled", Some(days_from_now(7))).await?;
    subscribed_user("canceled", Some(days_from_now(-1))).await?;
    let never_onboarded = User::factory().not_onboarded().create().await?;
    create!(BankingConnection::factory() { user_id: never_onboarded.id }).await?;
    User::factory().onboarded().create().await?;
    let deleted_connection = User::factory().onboarded().create().await?;
    let mut connection = create!(BankingConnection::factory() { user_id: deleted_connection.id }).await?;
    update!(connection {
        deleted_at: Some(laravel::now().timestamp())
    })
    .await?;

    let report = stuck_cohort_report::collect().await?;

    assert_eq!(report.snapshot.stuck_count, 4);
    assert_eq!(report.snapshot.onboarded_count, 10);
    assert!((report.stuck_pct() - 40.0).abs() < f64::EPSILON);
    Ok(())
}

#[laravel::test]
async fn the_first_snapshot_is_saved_with_no_delta(_app: Application) -> laravel::Result<()> {
    stuck_user().await?;
    subscribed_user("active", None).await?;

    let report = stuck_cohort_report::collect().await?;

    assert!(report.previous.is_none() && report.pct_delta.is_none() && report.stuck_delta.is_none());
    let saved = StuckCohortSnapshot::query().get().await?;
    assert_eq!(saved.len(), 1);
    assert_eq!((saved[0].stuck_count, saved[0].onboarded_count), (1, 2));
    assert_eq!(saved[0].stuck_pct.to_string(), "50.00");
    Ok(())
}

#[laravel::test]
async fn the_delta_is_against_the_latest_earlier_snapshot(app: Application) -> laravel::Result<()> {
    app.travel_to(noon());
    snapshot(today() - laravel::time::ToSpan::days(7), 10, 2, 20.0).await?;
    for _ in 0..6 {
        stuck_user().await?;
    }
    for _ in 0..4 {
        subscribed_user("active", None).await?;
    }

    let report = stuck_cohort_report::collect().await?;

    assert!((report.stuck_pct() - 60.0).abs() < f64::EPSILON);
    assert!(report.previous.is_some());
    assert_eq!(report.pct_delta, Some(40.0));
    assert_eq!(report.stuck_delta, Some(4));
    Ok(())
}

#[laravel::test]
async fn one_snapshot_is_kept_per_day_across_runs(app: Application) -> laravel::Result<()> {
    app.travel_to(noon());
    stuck_user().await?;

    stuck_cohort_report::collect().await?;
    stuck_cohort_report::collect().await?;

    let today = StuckCohortSnapshot::query()
        .filter(StuckCohortSnapshot::date.eq(today()))
        .get()
        .await?;
    assert_eq!(today.len(), 1);
    Ok(())
}

fn with_the_cohort_webhook() -> Application {
    app::testing::configure()
        .with_env("DISCORD_AI_COHORT_WEBHOOK_URL", "https://discord.test/hook")
        .create()
}

fn with_the_default_webhook_only() -> Application {
    app::testing::configure()
        .with_env("DISCORD_WEBHOOK_URL", "https://discord.test/default")
        .create()
}

#[laravel::test(app = with_the_cohort_webhook)]
async fn no_discord_prints_without_posting(app: Application) -> laravel::Result<()> {
    let discord = http::fake().with(DISCORD, http::response().status(204));
    stuck_user().await?;
    subscribed_user("active", None).await?;

    app.command("stats:stuck-cohort-report --no-discord")
        .await
        .assert_successful();

    discord.assert_nothing_sent();
    Ok(())
}

#[laravel::test(app = with_the_cohort_webhook)]
async fn the_embed_is_posted_to_the_cohort_webhook(app: Application) -> laravel::Result<()> {
    let discord = http::fake().with(DISCORD, http::response().status(204));
    stuck_user().await?;
    subscribed_user("active", None).await?;

    app.command("stats:stuck-cohort-report").await.assert_successful();

    discord.assert_sent(|request| {
        let embed = &request.data()["embeds"][0];
        let description = embed["description"].as_str().unwrap_or_default();
        request.url() == "https://discord.test/hook"
            && embed["title"]
                .as_str()
                .is_some_and(|title| title.contains("Stuck Cohort"))
            && description.contains("Stuck       1")
            && description.contains("Onboarded   2")
            && description.contains("Stuck rate  50%")
    });
    Ok(())
}

#[laravel::test(app = with_the_cohort_webhook)]
async fn the_embed_reports_the_week_over_week_delta(app: Application) -> laravel::Result<()> {
    app.travel_to(noon());
    let discord = http::fake().with(DISCORD, http::response().status(204));
    snapshot(today() - laravel::time::ToSpan::days(7), 4, 1, 25.0).await?;
    for _ in 0..2 {
        stuck_user().await?;
        subscribed_user("active", None).await?;
    }

    app.command("stats:stuck-cohort-report").await.assert_successful();

    discord.assert_sent(|request| {
        let description = request.data()["embeds"][0]["description"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        description.contains("+25 pp") && description.contains("+1 stuck")
    });
    Ok(())
}

#[laravel::test(app = with_the_default_webhook_only)]
async fn without_a_cohort_webhook_the_default_one_is_used(app: Application) -> laravel::Result<()> {
    let discord = http::fake().with(DISCORD, http::response().status(204));
    stuck_user().await?;

    app.command("stats:stuck-cohort-report").await.assert_successful();

    discord.assert_sent(|request| request.url() == "https://discord.test/default");
    Ok(())
}
