//! The bell: one table for everything that happens in an account, a badge and a panel on every
//! page, and a full page behind it (`NotificationCenterTest.php`), and the cross-check against
//! PHP's feed over random rows of every kind in [`cross_check`].

mod support;

#[path = "notification_center/cross_check.rs"]
mod cross_check;

use app::jobs::drip::SendMonthlySummaryEmailJob;
use app::models::{MonthlySummary, User};
use app::notifications::MonthlySummaryReady;
use app::services::monthly_summary::card::DISK;
use laravel::db::{self, col};
use laravel::model::{create, update};
use laravel::notification;
use laravel::storage;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::Value;

use support::chromium::chromium;

async fn reader_with_report(app: &Application) -> laravel::Result<(User, MonthlySummary)> {
    app.travel_to("2026-03-10T09:00:00Z".parse::<Timestamp>()?);
    let mut user = create!(User::factory().onboarded() { currency_code: "EUR", locale: Some("en".to_owned()) }).await?;
    let space = user.active_space().await?;
    let summary = create!(MonthlySummary::factory().sent() { user_id: user.id, space_id: space.id }).await?;

    Ok((user, summary))
}

async fn ring_bell(user: &User, summary: &MonthlySummary) -> laravel::Result<()> {
    notification::to(user)
        .send(MonthlySummaryReady {
            summary: summary.clone(),
        })
        .await
}

fn rows_of(user: &User) -> db::Builder {
    db::table("notifications").filter(col("notifiable_id").eq(user.id))
}

async fn unread(user: &User) -> laravel::Result<u64> {
    rows_of(user).filter(col("read_at").is_null()).count().await
}

async fn first_row_id(user: &User) -> laravel::Result<String> {
    Ok(rows_of(user).pluck::<String>("id").await?.remove(0))
}

/// The `notifications` prop a page shares.
async fn bell_on(app: &Application, path: &str, user: &User) -> Value {
    let response = app.get(path).acting_as(user).await;
    let page = response.assert_ok().assert_inertia();

    page.page().props.get("notifications").cloned().unwrap_or(Value::Null)
}

async fn dismissed(summary: &MonthlySummary) -> laravel::Result<bool> {
    Ok(MonthlySummary::find_or_fail(summary.id).await?.dismissed_at.is_some())
}

#[laravel::test]
async fn it_rings_the_bell_once_when_the_report_goes_out_however_often_the_send_is_retried(
    app: Application,
) -> laravel::Result<()> {
    let _disk = storage::fake(DISK)?;
    let (_chromium, _) = chromium();
    let _mail = laravel::mail::fake();
    let (user, summary) = reader_with_report(&app).await?;
    update!(MonthlySummary::query().filter(MonthlySummary::id.eq(summary.id)) { sent_at: None::<Timestamp> }).await?;

    for _ in 0..2 {
        // A worker that died between ringing and stamping `sent_at` retries with the stamp
        // still missing; the row already there is what stops a second ring.
        update!(MonthlySummary::query().filter(MonthlySummary::id.eq(summary.id)) { sent_at: None::<Timestamp> })
            .await?;
        app.job(SendMonthlySummaryEmailJob {
            user: user.clone(),
            summary: MonthlySummary::find_or_fail(summary.id).await?,
        })
        .await
        .assert_succeeded();
    }

    assert_eq!(rows_of(&user).count().await?, 1);
    let data: Value = serde_json::from_str(&rows_of(&user).pluck::<String>("data").await?[0])?;
    assert_eq!(data["summary_id"], summary.id.to_string());
    assert_eq!(data["period"], summary.period);
    assert!(data["headline"].as_str().is_some_and(|headline| !headline.is_empty()));
    assert_eq!(unread(&user).await?, 1);

    Ok(())
}

#[laravel::test]
async fn it_shares_the_badge_and_the_latest_rows_with_every_page(app: Application) -> laravel::Result<()> {
    let (user, summary) = reader_with_report(&app).await?;
    ring_bell(&user, &summary).await?;
    let data: Value = serde_json::from_str(&rows_of(&user).pluck::<String>("data").await?[0])?;

    let bell = bell_on(&app, "/dashboard", &user).await;

    assert_eq!(bell["unread"], 1);
    assert_eq!(bell["recent"].as_array().map(Vec::len), Some(1));
    let row = &bell["recent"][0];
    assert_eq!(row["kind"], "monthly_summary");
    assert_eq!(row["url"], laravel::url::to(&format!("/summaries/{}", summary.id)));
    assert_eq!(row["read_at"], Value::Null);
    assert_eq!(row["body"], data["headline"]);

    Ok(())
}

#[laravel::test]
async fn it_names_the_month_in_the_reader_s_language(app: Application) -> laravel::Result<()> {
    let (user, summary) = reader_with_report(&app).await?;
    update!(User::query().filter(User::id.eq(user.id)) { locale: Some("es".to_owned()) }).await?;
    update!(MonthlySummary::query().filter(MonthlySummary::id.eq(summary.id)) { period: "2026-08" }).await?;
    let user = User::find_or_fail(user.id).await?;
    ring_bell(&user, &MonthlySummary::find_or_fail(summary.id).await?).await?;

    let bell = bell_on(&app, "/dashboard", &user).await;

    assert_eq!(bell["recent"][0]["title"], "Tu resumen de agosto está listo");

    Ok(())
}

#[laravel::test]
async fn it_keeps_the_bell_six_rows_deep_and_counts_the_rest_in_the_badge(app: Application) -> laravel::Result<()> {
    let (user, summary) = reader_with_report(&app).await?;
    for _ in 0..7 {
        ring_bell(&user, &summary).await?;
    }

    let bell = bell_on(&app, "/dashboard", &user).await;

    assert_eq!(bell["unread"], 7);
    assert_eq!(bell["recent"].as_array().map(Vec::len), Some(6));

    Ok(())
}

fn app_with_subscriptions() -> Application {
    app::testing::configure()
        .with_env("SUBSCRIPTIONS_ENABLED", "true")
        .create()
}

#[laravel::test(app = app_with_subscriptions)]
async fn it_answers_outside_the_paywall_because_the_bell_is_drawn_outside_it_too(
    app: Application,
) -> laravel::Result<()> {
    let (user, summary) = reader_with_report(&app).await?;
    ring_bell(&user, &summary).await?;
    let row = first_row_id(&user).await?;

    app.get("/dashboard").acting_as(&user).await.assert_redirect();
    app.get("/notifications").acting_as(&user).await.assert_ok();
    app.get(format!("/notifications/{row}"))
        .acting_as(&user)
        .await
        .assert_redirect_to(laravel::url::to(&format!("/summaries/{}", summary.id)));
    app.post("/notifications/read-all")
        .acting_as(&user)
        .await
        .assert_no_content();

    Ok(())
}

#[laravel::test]
async fn it_lists_everything_on_its_own_page(app: Application) -> laravel::Result<()> {
    let (user, summary) = reader_with_report(&app).await?;
    ring_bell(&user, &summary).await?;

    app.get("/notifications")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("notifications/index")
        .satisfies("notifications", |rows: Vec<Value>| {
            rows.len() == 1 && rows[0]["kind"] == "monthly_summary"
        });

    Ok(())
}

#[laravel::test]
async fn it_opening_a_row_marks_it_read_puts_the_notice_away_and_lands_on_the_report(
    app: Application,
) -> laravel::Result<()> {
    let (user, summary) = reader_with_report(&app).await?;
    ring_bell(&user, &summary).await?;
    let row = first_row_id(&user).await?;

    app.get(format!("/notifications/{row}"))
        .acting_as(&user)
        .await
        .assert_redirect_to(laravel::url::to(&format!("/summaries/{}", summary.id)));

    assert_eq!(unread(&user).await?, 0);
    assert!(dismissed(&summary).await?);

    Ok(())
}

#[laravel::test]
async fn it_marks_everything_read_in_one_go_without_a_redirect(app: Application) -> laravel::Result<()> {
    let (user, summary) = reader_with_report(&app).await?;
    ring_bell(&user, &summary).await?;
    ring_bell(&user, &summary).await?;

    app.post("/notifications/read-all")
        .acting_as(&user)
        .await
        .assert_no_content();

    assert_eq!(unread(&user).await?, 0);
    assert!(dismissed(&summary).await?);

    Ok(())
}

#[laravel::test]
async fn it_reading_the_report_marks_its_row_read(app: Application) -> laravel::Result<()> {
    let (user, summary) = reader_with_report(&app).await?;
    ring_bell(&user, &summary).await?;

    app.get(format!("/summaries/{}", summary.id))
        .acting_as(&user)
        .await
        .assert_ok();

    assert_eq!(unread(&user).await?, 0);

    Ok(())
}

#[laravel::test]
async fn it_dismissing_the_notice_marks_its_row_read(app: Application) -> laravel::Result<()> {
    let (user, summary) = reader_with_report(&app).await?;
    ring_bell(&user, &summary).await?;

    app.post(format!("/summaries/{}/dismiss", summary.id))
        .acting_as(&user)
        .await
        .assert_no_content();

    assert_eq!(unread(&user).await?, 0);

    Ok(())
}

#[laravel::test]
async fn it_will_not_open_another_reader_s_row(app: Application) -> laravel::Result<()> {
    let (user, summary) = reader_with_report(&app).await?;
    ring_bell(&user, &summary).await?;
    let row = first_row_id(&user).await?;
    let stranger = create!(User::factory().onboarded() {}).await?;

    app.get(format!("/notifications/{row}"))
        .acting_as(&stranger)
        .await
        .assert_not_found();

    assert_eq!(unread(&user).await?, 1);

    Ok(())
}

#[laravel::test]
async fn it_shows_guests_and_readers_still_onboarding_no_bell(app: Application) -> laravel::Result<()> {
    let user = create!(User::factory().not_onboarded() {}).await?;

    assert_eq!(bell_on(&app, "/onboarding", &user).await, Value::Null);

    Ok(())
}
