//! The send window of `email:monthly-summary`: the report waits until the 3rd and then retries
//! daily until the 10th; the hour is the reader's own, not Madrid's; and a month still moving isn't
//! reported until it stops, except on the last day, when it goes out anyway.

use app::enums::{BankingConnectionStatus, CategoryType, DripEmailType};
use app::jobs::drip::{SendMonthlySummaryEmailJob, SendMonthlySummaryReminderEmailJob};
use app::models::{Account, BankingConnection, Category, Transaction, User, UserMailLog, UserSetting};
use app::services::monthly_summary::{readiness, summaries};
use app::support::dates::year_month;
use laravel::model::{create, update};
use laravel::queue::{self, QueueFake};
use laravel::testing::prelude::*;
use laravel::time::civil::{Date, date};
use laravel::time::tz::TimeZone;
use laravel::time::{Timestamp, ToSpan};

const MADRID: &str = "Europe/Madrid";
const BOGOTA: &str = "America/Bogota";

/// The clock at 09:00 in `zone` on `day` of October 2026, the hour the command sends at.
fn travel_to_window_day(app: &Application, day: i8, zone: &str) {
    let at = date(2026, 10, day)
        .at(9, 0, 0, 0)
        .to_zoned_datetime(TimeZone::get(zone).unwrap())
        .unwrap()
        .timestamp();
    app.travel_to(at);
}

fn now() -> Timestamp {
    laravel::now().timestamp()
}

fn today() -> Date {
    laravel::now().date()
}

/// The month that closed: September 2026.
fn closed_month() -> Date {
    today().first_of_month().saturating_sub(1.month())
}

fn midnight(day: Date) -> Timestamp {
    app::support::dates::utc(day.at(0, 0, 0, 0))
}

/// An onboarded reader with a closed month worth reporting.
async fn reader_with_closed_month(zone: &str) -> laravel::Result<User> {
    let user = create!(User::factory().onboarded() {
        currency_code: "EUR",
        timezone: Some(zone.to_owned()),
        last_active_at: Some(now() - 48.hours()),
    })
    .await?;
    let account = create!(Account::factory() { user_id: user.id, currency_code: "EUR" }).await?;
    let category = create!(Category::factory() { user_id: user.id, r#type: CategoryType::Expense }).await?;
    let booked = closed_month().saturating_add(4.days());
    create!(Transaction::factory() {
        user_id: user.id,
        account_id: account.id,
        category_id: Some(category.id),
        currency_code: "EUR",
        amount: -50000,
        transaction_date: booked,
        created_at: Some(midnight(booked)),
    })
    .await?;

    Ok(user)
}

/// Something happened in the new month, so the closed one is settled.
async fn with_activity_in_the_new_month(user: &User) -> laravel::Result<()> {
    let account = Account::query()
        .filter(Account::user_id.eq(user.id))
        .first()
        .await?
        .expect("the reader's account");
    let booked = today().first_of_month().saturating_add(1.day());
    create!(Transaction::factory() {
        user_id: user.id,
        account_id: account.id,
        currency_code: "EUR",
        amount: -1000,
        transaction_date: booked,
        created_at: Some(midnight(booked)),
    })
    .await?;

    Ok(())
}

async fn run(app: &Application) {
    app.command("email:monthly-summary").await.assert_successful();
}

/// Neither the report nor the reminder went out.
fn assert_no_summary_mail(queue: &QueueFake) {
    queue.assert_not_pushed::<SendMonthlySummaryEmailJob>();
    queue.assert_not_pushed::<SendMonthlySummaryReminderEmailJob>();
}

#[laravel::test]
async fn nothing_goes_out_before_the_window_opens(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    travel_to_window_day(&app, 2, MADRID);
    with_activity_in_the_new_month(&reader_with_closed_month(MADRID).await?).await?;

    run(&app).await;

    assert_no_summary_mail(&queue);

    Ok(())
}

#[laravel::test]
async fn the_report_goes_out_on_the_first_day_when_the_month_is_settled(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    travel_to_window_day(&app, 3, MADRID);
    let user = reader_with_closed_month(MADRID).await?;
    with_activity_in_the_new_month(&user).await?;

    run(&app).await;

    let period = year_month(closed_month());
    queue.assert_pushed_where::<SendMonthlySummaryEmailJob>(|pushed| {
        let job = pushed.job();
        job.user.id == user.id && job.summary.period == period && job.summary.complete
    });

    Ok(())
}

#[laravel::test]
async fn a_month_still_moving_gets_the_reminder_instead(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    travel_to_window_day(&app, 3, MADRID);
    let user = reader_with_closed_month(MADRID).await?;

    run(&app).await;

    let period = year_month(closed_month());
    queue.assert_pushed_where::<SendMonthlySummaryReminderEmailJob>(|pushed| {
        pushed.job().user.id == user.id && pushed.job().period == period && pushed.job().deadline == "2026-10-10"
    });
    queue.assert_not_pushed::<SendMonthlySummaryEmailJob>();

    Ok(())
}

#[laravel::test]
async fn the_days_between_stay_quiet_without_reminding_twice(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    travel_to_window_day(&app, 5, MADRID);
    reader_with_closed_month(MADRID).await?;

    run(&app).await;

    assert_no_summary_mail(&queue);

    Ok(())
}

#[laravel::test]
async fn the_last_day_sends_the_report_even_when_the_month_never_settled(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    travel_to_window_day(&app, 10, MADRID);
    let user = reader_with_closed_month(MADRID).await?;

    run(&app).await;

    queue.assert_pushed_where::<SendMonthlySummaryEmailJob>(|pushed| {
        pushed.job().user.id == user.id && !pushed.job().summary.complete
    });

    Ok(())
}

#[laravel::test]
async fn a_successful_bank_sync_settles_the_month(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    travel_to_window_day(&app, 3, MADRID);
    let user = reader_with_closed_month(MADRID).await?;
    create!(BankingConnection::factory() {
        user_id: user.id,
        status: BankingConnectionStatus::Active,
        last_synced_at: Some(midnight(today().first_of_month().saturating_add(1.day()))),
    })
    .await?;

    run(&app).await;

    queue.assert_pushed::<SendMonthlySummaryEmailJob>();

    Ok(())
}

/// 09:00 in Bogotá is 16:00 in Madrid, so a Madrid-hour command would miss this reader entirely.
#[laravel::test]
async fn it_sends_at_nine_in_the_readers_own_timezone(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    travel_to_window_day(&app, 3, MADRID);
    let user = reader_with_closed_month(BOGOTA).await?;
    with_activity_in_the_new_month(&user).await?;

    run(&app).await;
    queue.assert_not_pushed::<SendMonthlySummaryEmailJob>();

    travel_to_window_day(&app, 3, BOGOTA);
    run(&app).await;
    queue.assert_pushed::<SendMonthlySummaryEmailJob>();

    Ok(())
}

#[laravel::test]
async fn the_same_month_is_never_reported_twice(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    travel_to_window_day(&app, 3, MADRID);
    let mut user = reader_with_closed_month(MADRID).await?;
    with_activity_in_the_new_month(&user).await?;
    let space = user.active_space().await?;
    create!(UserMailLog {
        user_id: user.id,
        email_type: DripEmailType::MonthlySummary,
        email_identifier: format!("{}:{}", year_month(closed_month()), space.id),
        sent_at: now(),
    })
    .await?;

    run(&app).await;

    assert_no_summary_mail(&queue);

    Ok(())
}

#[laravel::test]
async fn readers_who_turned_the_summary_off_are_skipped(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    travel_to_window_day(&app, 3, MADRID);
    let user = reader_with_closed_month(MADRID).await?;
    with_activity_in_the_new_month(&user).await?;
    let switched = update!(UserSetting::query().filter(UserSetting::user_id.eq(user.id)) {
        notify_monthly_summary: false,
    })
    .await?;
    if switched == 0 {
        create!(UserSetting::factory() { user_id: user.id, notify_monthly_summary: false }).await?;
    }

    run(&app).await;

    assert_no_summary_mail(&queue);

    Ok(())
}

/// Onboarded and active, but never a transaction: nothing to nudge towards, nothing to report.
#[laravel::test]
async fn a_reader_with_no_month_at_all_is_not_reminded(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    travel_to_window_day(&app, 3, MADRID);
    create!(User::factory().onboarded() { timezone: Some(MADRID.to_owned()), last_active_at: Some(now()) }).await?;

    run(&app).await;

    assert_no_summary_mail(&queue);

    Ok(())
}

#[laravel::test]
async fn a_dormant_reader_is_not_reminded(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    travel_to_window_day(&app, 3, MADRID);
    let user = reader_with_closed_month(MADRID).await?;
    update!(User::query().filter(User::id.eq(user.id)) { last_active_at: Some(now() - (120 * 24).hours()) }).await?;

    run(&app).await;

    assert_no_summary_mail(&queue);

    Ok(())
}

#[laravel::test]
async fn a_dry_run_says_what_it_would_queue_and_queues_nothing(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    travel_to_window_day(&app, 3, MADRID);
    let user = reader_with_closed_month(MADRID).await?;
    with_activity_in_the_new_month(&user).await?;

    app.command("email:monthly-summary --dry-run")
        .await
        .assert_successful()
        .assert_output_contains(&format!("would send {} — {}", user.email, year_month(closed_month())))
        .assert_error_output_contains("Queued 1 monthly summary email(s).");

    assert_no_summary_mail(&queue);

    Ok(())
}

#[laravel::test]
async fn one_reader_by_id_is_sent_whatever_the_hour(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    app.travel_to("2026-10-05T22:00:00Z".parse::<Timestamp>()?);
    let user = reader_with_closed_month(MADRID).await?;
    with_activity_in_the_new_month(&user).await?;

    app.command(&format!("email:monthly-summary --user={}", user.id))
        .await
        .assert_successful();

    queue.assert_pushed_where::<SendMonthlySummaryEmailJob>(|pushed| pushed.job().user.id == user.id);

    Ok(())
}

/// A summary frozen while the month was still moving is frozen again once it completes, unless it
/// already went out.
#[laravel::test]
async fn an_incomplete_unsent_summary_is_frozen_again_once_the_month_completes(
    app: Application,
) -> laravel::Result<()> {
    travel_to_window_day(&app, 3, MADRID);
    let mut user = reader_with_closed_month(MADRID).await?;

    let first = summaries::freeze(&mut user, closed_month(), false)
        .await?
        .expect("a summary");
    assert!(!first.complete);
    with_activity_in_the_new_month(&user).await?;
    assert!(readiness::is_ready(&user, closed_month()).await?);

    let refrozen = summaries::freeze(&mut user, closed_month(), true)
        .await?
        .expect("a summary");
    assert_eq!(refrozen.id, first.id);
    assert!(refrozen.complete);

    let again = summaries::freeze(&mut user, closed_month(), false)
        .await?
        .expect("a summary");
    assert!(again.complete, "a complete summary never goes back");

    Ok(())
}

fn app_with_drip_emails_off() -> Application {
    app::testing::configure()
        .with_env("DRIP_EMAILS_ENABLED", "false")
        .create()
}

#[laravel::test(app = app_with_drip_emails_off)]
async fn nothing_goes_out_while_drip_emails_are_off(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    travel_to_window_day(&app, 3, MADRID);
    with_activity_in_the_new_month(&reader_with_closed_month(MADRID).await?).await?;

    app.command("email:monthly-summary")
        .await
        .assert_successful()
        .assert_error_output_contains("Drip emails are disabled. Nothing to do.");

    assert_no_summary_mail(&queue);

    Ok(())
}

/// A reader with no timezone recorded is taken to be in the fallback zone, Madrid.
#[laravel::test]
async fn a_reader_without_a_timezone_goes_out_on_madrid_time(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    travel_to_window_day(&app, 3, MADRID);
    let user = reader_with_closed_month(MADRID).await?;
    with_activity_in_the_new_month(&user).await?;
    update!(User::query().filter(User::id.eq(user.id)) { timezone: None }).await?;

    run(&app).await;

    queue.assert_pushed_where::<SendMonthlySummaryEmailJob>(|pushed| pushed.job().user.id == user.id);

    Ok(())
}

/// Only canonical timezone names are polled, so a reader stored under an alias such as `US/Eastern`
/// is never due, even at nine on the alias's own clock.
#[laravel::test]
async fn a_reader_under_a_timezone_alias_is_never_due(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    travel_to_window_day(&app, 3, "America/New_York");
    let user = reader_with_closed_month("US/Eastern").await?;
    with_activity_in_the_new_month(&user).await?;

    run(&app).await;

    queue.assert_not_pushed::<SendMonthlySummaryEmailJob>();
    assert!(app::support::timezone::is_canonical_identifier("America/New_York"));
    assert!(app::support::timezone::is_canonical_identifier("UTC"));
    assert!(!app::support::timezone::is_canonical_identifier("US/Eastern"));

    Ok(())
}

#[laravel::test]
async fn a_month_can_be_named_and_a_malformed_one_is_refused(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    // The 20th, outside the window: `--user` ignores it, and `--month` names the month to report.
    app.travel_to("2026-11-20T12:00:00Z".parse::<Timestamp>()?);
    // October booked, then a month later, when last month would be November.
    let user = reader_with_closed_month(MADRID).await?;
    with_activity_in_the_new_month(&user).await?;
    app.travel_to("2026-12-20T12:00:00Z".parse::<Timestamp>()?);

    app.command(&format!("email:monthly-summary --user={} --month=2026-10", user.id))
        .await
        .assert_successful();
    app.command("email:monthly-summary --month=October")
        .await
        .assert_failed();

    queue.assert_pushed_where::<SendMonthlySummaryEmailJob>(|pushed| {
        pushed.job().user.id == user.id && pushed.job().summary.period == "2026-10"
    });

    Ok(())
}

#[laravel::test]
async fn a_user_option_that_is_not_an_id_matches_nobody(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    travel_to_window_day(&app, 3, MADRID);
    let user = reader_with_closed_month(MADRID).await?;
    with_activity_in_the_new_month(&user).await?;

    app.command(&format!("email:monthly-summary --user={}", user.email))
        .await
        .assert_successful();

    assert_no_summary_mail(&queue);

    Ok(())
}

/// The month before today's on any day, also when it lacks today's: there is no 29 February 2026 nor
/// 31 November.
#[laravel::test]
async fn last_month_is_the_calendar_month_before_todays(app: Application) -> laravel::Result<()> {
    for (now, month) in [
        ("2026-03-29T12:00:00Z", date(2026, 2, 1)),
        ("2026-10-03T12:00:00Z", date(2026, 9, 1)),
        ("2026-12-31T12:00:00Z", date(2026, 11, 1)),
        ("2027-01-31T12:00:00Z", date(2026, 12, 1)),
    ] {
        app.travel_to(now.parse::<Timestamp>()?);
        assert_eq!(app::console::monthly_summary::closed_month(None)?, month, "{now}");
    }

    Ok(())
}

/// Readers are paged by id, a hundred at a time, past the first page.
#[laravel::test]
async fn every_reader_is_reached_however_many_pages_there_are(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    travel_to_window_day(&app, 3, MADRID);
    for _ in 0..105 {
        let user = create!(User::factory().onboarded() {
            timezone: Some(MADRID.to_owned()),
            last_active_at: Some(now()),
        })
        .await?;
        // A reminder each: no month booked, active, and the history before it.
        let account = create!(Account::factory() { user_id: user.id }).await?;
        create!(Transaction::factory() {
            user_id: user.id,
            account_id: account.id,
            transaction_date: closed_month().saturating_sub(1.month()).saturating_add(4.days()),
        })
        .await?;
    }

    run(&app).await;

    queue.assert_pushed_times::<SendMonthlySummaryReminderEmailJob>(105);

    Ok(())
}
