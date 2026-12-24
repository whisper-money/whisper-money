//! What `savings-goals:generate-periods` tells a user about their monthly goals: the bell row when
//! a month closes and the month-end reminder email (`MonthlySavingsGoalNotificationsTest`), and the
//! cross-check against PHP over random users in [`cross_check`].

#[path = "savings_goal_notifications/cross_check.rs"]
mod cross_check;

use app::enums::AccountType;
use app::jobs::SendMonthlySavingsGoalReminderEmail;
use app::mail::MonthlySavingsGoalReminderEmail;
use app::models::{Account, SavingsGoal, SavingsGoalPeriod, Transaction, User};
use app::services::savings_goals::periods::{self, Targets};
use laravel::db::{self, col};
use laravel::mail;
use laravel::model::{create, update};
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::date;
use serde_json::Value;

fn travel(app: &Application, instant: &str) -> laravel::Result<()> {
    app.travel_to(instant.parse::<Timestamp>()?);
    Ok(())
}

async fn generate(app: &Application) {
    app.command("savings-goals:generate-periods").await.assert_successful();
}

async fn notices_user() -> laravel::Result<User> {
    create!(User::factory().onboarded() { currency_code: "EUR" }).await
}

/// A monthly goal of €300 a month, its months opened as the command would.
async fn notices_goal(user: &User, name: &str) -> laravel::Result<SavingsGoal> {
    let goal = create!(SavingsGoal::factory().monthly(30_000) { name: name })
        .recycle(user)
        .await?;
    opened(goal).await
}

async fn opened(mut goal: SavingsGoal) -> laravel::Result<SavingsGoal> {
    goal.load(SavingsGoal::user).await?;
    periods::advance(&mut Targets::default(), &goal).await?;
    Ok(goal)
}

async fn notices_save(goal: &SavingsGoal, amount: i64, day: &str) -> laravel::Result<()> {
    let account = create!(Account::factory() { user_id: goal.user_id, r#type: AccountType::Savings }).await?;
    let transaction = create!(Transaction::factory() {
        user_id: goal.user_id,
        account_id: account.id,
        amount: amount,
        transaction_date: day.parse::<laravel::time::civil::Date>()?,
    })
    .await?;
    transaction
        .attach_labels([goal.label_id.expect("the goal's label")])
        .await?;
    Ok(())
}

async fn bell(user: &User) -> laravel::Result<Vec<(String, Value)>> {
    let rows = || {
        db::table("notifications")
            .filter(col("notifiable_id").eq(user.id))
            .order_by("created_at")
            .order_by("id")
    };
    let kinds = rows().pluck::<String>("type").await?;
    let data = rows().pluck::<String>("data").await?;

    kinds
        .into_iter()
        .zip(data)
        .map(|(kind, data)| Ok((kind, serde_json::from_str(&data)?)))
        .collect()
}

async fn period_of(goal: &SavingsGoal, month: laravel::time::civil::Date) -> laravel::Result<SavingsGoalPeriod> {
    Ok(SavingsGoalPeriod::query()
        .filter(SavingsGoalPeriod::savings_goal_id.eq(goal.id) & SavingsGoalPeriod::month.eq(month))
        .first()
        .await?
        .expect("the period"))
}

/// The bell's full page, newest first, as the reader reads it.
async fn feed(app: &Application, user: &User) -> Vec<Value> {
    let response = app.get("/notifications").acting_as(user).await;
    let page = response.assert_ok().assert_inertia();

    page.page().props["notifications"]
        .as_array()
        .cloned()
        .unwrap_or_default()
}

fn reminders(fake: &mail::MailFake) -> Vec<MonthlySavingsGoalReminderEmail> {
    fake.sent::<MonthlySavingsGoalReminderEmail>()
        .iter()
        .map(|sent| sent.mailable().clone())
        .collect()
}

#[laravel::test]
async fn closing_a_month_rings_the_bell_once_with_how_it_went(app: Application) -> laravel::Result<()> {
    let _mail = mail::fake();
    travel(&app, "2026-10-15T00:00:00Z")?;
    let user = notices_user().await?;
    let goal = notices_goal(&user, "Emergency fund").await?;
    notices_save(&goal, 31_000, "2026-10-20").await?;

    travel(&app, "2026-11-01T03:00:00Z")?;
    generate(&app).await;
    generate(&app).await;

    let rows = bell(&user).await?;
    assert_eq!(rows.len(), 1);
    let (kind, data) = &rows[0];
    assert_eq!(kind, "App\\Notifications\\MonthlySavingsGoalClosed");
    assert_eq!(data["savings_goal_id"], goal.id.to_string());
    assert_eq!(data["goal_name"], "Emergency fund");
    assert_eq!(data["month"], "2026-10");
    assert_eq!(data["saved"], 31_000);
    assert_eq!(data["target"], 30_000);
    assert_eq!(data["difference"], 1_000);
    assert_eq!(data["met"], true);
    assert_eq!(data["streak"], 1);
    assert_eq!(data["currency_code"], "EUR");

    let row = &feed(&app, &user).await[0];
    assert_eq!(row["kind"], "monthly_savings_goal");
    assert_eq!(row["title"], "Emergency fund: October goal met");
    assert_eq!(
        row["figure"],
        serde_json::json!({ "type": "money", "value": 1000, "currency": "EUR" })
    );
    assert_eq!(row["url"], laravel::url::to(&format!("/savings-goals/{}", goal.id)));

    Ok(())
}

#[laravel::test]
async fn a_missed_month_says_by_how_much(app: Application) -> laravel::Result<()> {
    let _mail = mail::fake();
    travel(&app, "2026-10-15T00:00:00Z")?;
    let user = notices_user().await?;
    let goal = notices_goal(&user, "Japan trip").await?;
    notices_save(&goal, 24_000, "2026-10-20").await?;

    travel(&app, "2026-11-01T03:00:00Z")?;
    generate(&app).await;

    let rows = bell(&user).await?;
    assert_eq!(rows[0].1["met"], false);
    assert_eq!(rows[0].1["difference"], -6_000);
    let row = &feed(&app, &user).await[0];
    assert_eq!(row["title"], "Japan trip: October goal missed");
    assert_eq!(row["figure"]["value"], -6_000);

    Ok(())
}

#[laravel::test]
async fn months_filled_in_after_an_outage_do_not_each_ring_the_bell(app: Application) -> laravel::Result<()> {
    let _mail = mail::fake();
    travel(&app, "2026-07-15T00:00:00Z")?;
    let user = notices_user().await?;
    notices_goal(&user, "Fund").await?;

    travel(&app, "2026-11-02T00:00:00Z")?;
    generate(&app).await;

    let rows = bell(&user).await?;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].1["month"], "2026-10");

    Ok(())
}

#[laravel::test]
async fn the_month_end_reminder_goes_out_once_with_five_days_left_when_the_goal_is_behind(
    app: Application,
) -> laravel::Result<()> {
    let fake = mail::fake();
    travel(&app, "2026-10-20T09:00:00Z")?;
    let user = notices_user().await?;
    let goal = notices_goal(&user, "Fund").await?;
    notices_save(&goal, 12_000, "2026-10-06").await?;

    travel(&app, "2026-10-26T09:00:00Z")?;
    generate(&app).await;
    fake.assert_nothing_sent();

    travel(&app, "2026-10-27T09:00:00Z")?;
    generate(&app).await;
    travel(&app, "2026-10-28T09:00:00Z")?;
    generate(&app).await;

    let sent = reminders(&fake);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].goals, vec![("Fund".to_owned(), 40)]);
    assert_eq!(sent[0].days_left, 5);
    fake.assert_sent_where::<MonthlySavingsGoalReminderEmail>(|sent| sent.has_to(&user.email));
    assert!(
        period_of(&goal, date(2026, 10, 1))
            .await?
            .reminder_notified_at
            .is_some()
    );

    Ok(())
}

#[laravel::test]
async fn no_reminder_when_the_month_is_already_met_the_reminder_is_off_or_the_goal_is_archived(
    app: Application,
) -> laravel::Result<()> {
    for setup in ["met", "turned off", "archived"] {
        let fake = mail::fake();
        travel(&app, "2026-10-15T09:00:00Z")?;
        let user = notices_user().await?;
        match setup {
            "met" => notices_save(&notices_goal(&user, "Met").await?, 30_000, "2026-10-03").await?,
            "turned off" => {
                let goal = create!(SavingsGoal::factory().monthly(30_000) { notify_on_month_end_reminder: false })
                    .recycle(&user)
                    .await?;
                opened(goal).await?;
            }
            _ => {
                SavingsGoal::factory()
                    .monthly(30_000)
                    .archived(0)
                    .recycle(&user)
                    .create()
                    .await?;
            }
        }

        travel(&app, "2026-10-28T09:00:00Z")?;
        generate(&app).await;

        assert!(reminders(&fake).is_empty(), "{setup}");
    }

    Ok(())
}

#[laravel::test]
async fn a_goal_created_in_the_last_days_of_a_month_gets_neither_a_reminder_nor_a_verdict_for_it(
    app: Application,
) -> laravel::Result<()> {
    let fake = mail::fake();
    travel(&app, "2026-10-29T10:00:00Z")?;
    let user = notices_user().await?;
    notices_goal(&user, "Late").await?;

    generate(&app).await;
    travel(&app, "2026-11-01T07:00:00Z")?;
    generate(&app).await;

    fake.assert_nothing_sent();
    assert!(bell(&user).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn a_notice_that_fails_is_retried_on_the_next_run_instead_of_being_lost(app: Application) -> laravel::Result<()> {
    let _mail = mail::fake();
    travel(&app, "2026-10-15T00:00:00Z")?;
    let mut user = notices_user().await?;
    let goal = notices_goal(&user, "Fund").await?;
    travel(&app, "2026-11-01T07:00:00Z")?;

    // The bell can't be rung: its owner is gone for the run, as a `notify()` that throws.
    update!(user {
        deleted_at: Some(laravel::now().timestamp())
    })
    .await?;
    generate(&app).await;

    let period = period_of(&goal, date(2026, 10, 1)).await?;
    assert!(period.closed_at.is_some());
    assert!(period.closed_notified_at.is_none());

    update!(user {
        deleted_at: None::<Timestamp>
    })
    .await?;
    generate(&app).await;

    assert_eq!(bell(&user).await?.len(), 1);

    Ok(())
}

#[laravel::test]
async fn deleting_a_goal_takes_its_notices_out_of_the_bell(app: Application) -> laravel::Result<()> {
    let _mail = mail::fake();
    travel(&app, "2026-10-15T00:00:00Z")?;
    let user = notices_user().await?;
    let goal = notices_goal(&user, "Fund").await?;
    travel(&app, "2026-11-01T07:00:00Z")?;
    generate(&app).await;
    assert_eq!(bell(&user).await?.len(), 1);

    app.delete(format!("/savings-goals/{}", goal.id)).acting_as(&user).await;

    assert!(bell(&user).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn the_reminder_email_lists_each_goal_with_its_progress_never_an_amount(app: Application) -> laravel::Result<()> {
    travel(&app, "2026-10-26T09:00:00Z")?;
    let email = mail::render(MonthlySavingsGoalReminderEmail {
        locale: "en".to_owned(),
        user_name: "Ana".to_owned(),
        month: "2026-10".to_owned(),
        goals: vec![("Emergency fund".to_owned(), 40), ("Japan <trip>".to_owned(), 75)],
        days_left: 1,
        period_ids: Vec::new(),
    })?;
    let html = email.html().unwrap_or_default();

    assert!(html.contains("1 day left in October"));
    assert!(html.contains("these monthly goals are still short of their October target"));
    assert!(html.contains("Emergency fund</strong>: you are at 40% of it."));
    assert!(html.contains("Japan &lt;trip&gt;"));
    assert!(!html.contains('€'));
    assert_eq!(email.subject(), "1 day left to reach this month's savings targets");

    Ok(())
}

#[laravel::test]
async fn one_reminder_per_user_lists_every_goal_that_is_behind(app: Application) -> laravel::Result<()> {
    let fake = mail::fake();
    travel(&app, "2026-10-15T09:00:00Z")?;
    let user = notices_user().await?;
    let fund = notices_goal(&user, "Fund").await?;
    let trip = notices_goal(&user, "Trip").await?;
    let done = notices_goal(&user, "Done").await?;
    notices_save(&done, 30_000, "2026-10-05").await?;
    notices_goal(&notices_user().await?, "Other").await?;

    travel(&app, "2026-10-28T09:00:00Z")?;
    generate(&app).await;
    generate(&app).await;

    let sent = reminders(&fake);
    assert_eq!(sent.len(), 2);
    let mine = fake.sent::<MonthlySavingsGoalReminderEmail>();
    let mine = mine
        .iter()
        .find(|sent| sent.has_to(&user.email))
        .expect("the user's reminder");
    let names: Vec<&str> = mine.mailable().goals.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["Fund", "Trip"]);

    let october = date(2026, 10, 1);
    assert!(period_of(&fund, october).await?.reminder_notified_at.is_some());
    assert!(period_of(&trip, october).await?.reminder_notified_at.is_some());
    assert!(period_of(&done, october).await?.reminder_notified_at.is_none());

    Ok(())
}

#[laravel::test]
async fn a_reminder_whose_delivery_gives_up_is_sent_again_on_the_next_run(app: Application) -> laravel::Result<()> {
    let fake = mail::fake();
    travel(&app, "2026-10-15T09:00:00Z")?;
    let user = notices_user().await?;
    let goal = notices_goal(&user, "Fund").await?;

    travel(&app, "2026-10-28T09:00:00Z")?;
    generate(&app).await;
    let email = reminders(&fake).remove(0);
    let october = date(2026, 10, 1);
    assert!(period_of(&goal, october).await?.reminder_notified_at.is_some());

    // Delivery that gives up for good: an address no mailer can send to.
    let _ = SendMonthlySavingsGoalReminderEmail {
        user_id: user.id,
        to_email: "not an address".to_owned(),
        email,
    }
    .dispatch()
    .await;

    assert!(period_of(&goal, october).await?.reminder_notified_at.is_none());

    generate(&app).await;
    assert_eq!(reminders(&fake).len(), 2);

    Ok(())
}

#[laravel::test]
async fn the_reminder_waits_for_the_morning_run_not_the_one_just_after_midnight(
    app: Application,
) -> laravel::Result<()> {
    let fake = mail::fake();
    travel(&app, "2026-10-15T09:00:00Z")?;
    let user = notices_user().await?;
    notices_goal(&user, "Fund").await?;

    travel(&app, "2026-10-28T00:05:00Z")?;
    generate(&app).await;
    fake.assert_nothing_sent();

    travel(&app, "2026-10-28T07:00:00Z")?;
    generate(&app).await;
    assert_eq!(reminders(&fake).len(), 1);

    Ok(())
}

#[laravel::test]
async fn a_share_of_income_goal_with_no_income_yet_gets_no_reminder(app: Application) -> laravel::Result<()> {
    let fake = mail::fake();
    travel(&app, "2026-10-15T09:00:00Z")?;
    let user = notices_user().await?;
    let goal = SavingsGoal::factory()
        .income_rate(Decimal::from(20))
        .recycle(&user)
        .create()
        .await?;
    opened(goal).await?;

    travel(&app, "2026-10-28T09:00:00Z")?;
    generate(&app).await;

    fake.assert_nothing_sent();

    Ok(())
}

#[laravel::test]
async fn a_reminder_whose_user_left_before_it_went_out_is_not_sent_and_hands_the_goals_back(
    app: Application,
) -> laravel::Result<()> {
    let fake = mail::fake();
    travel(&app, "2026-10-15T09:00:00Z")?;
    let mut user = notices_user().await?;
    let goal = notices_goal(&user, "Fund").await?;
    travel(&app, "2026-10-28T09:00:00Z")?;
    generate(&app).await;
    let email = reminders(&fake).remove(0);
    update!(user {
        deleted_at: Some(laravel::now().timestamp())
    })
    .await?;

    // The queued send, run once its user is gone: PHP's mailable fails restoring them.
    let _ = SendMonthlySavingsGoalReminderEmail {
        user_id: user.id,
        to_email: user.email.clone(),
        email,
    }
    .dispatch()
    .await;

    assert_eq!(reminders(&fake).len(), 1);
    assert!(
        period_of(&goal, date(2026, 10, 1))
            .await?
            .reminder_notified_at
            .is_none()
    );

    Ok(())
}

#[laravel::test]
async fn october_closes_only_once_it_is_over_for_the_owner(app: Application) -> laravel::Result<()> {
    travel(&app, "2026-10-05T12:00:00Z")?;
    let user =
        create!(User::factory().onboarded() { currency_code: "EUR", timezone: "America/Argentina/Buenos_Aires" })
            .await?;
    let goal = notices_goal(&user, "Emergency fund").await?;
    notices_save(&goal, 31_000, "2026-10-20").await?;
    let months = async || {
        SavingsGoalPeriod::query()
            .filter(SavingsGoalPeriod::savings_goal_id.eq(goal.id))
            .order_by(SavingsGoalPeriod::month)
            .pluck(SavingsGoalPeriod::month)
            .await
    };

    travel(&app, "2026-11-01T00:30:00Z")?;
    generate(&app).await;

    assert_eq!(months().await?, [date(2026, 10, 1)]);
    assert!(period_of(&goal, date(2026, 10, 1)).await?.closed_at.is_none());
    assert!(bell(&user).await?.is_empty());

    for now in ["2026-11-01T03:00:00Z", "2026-11-01T04:00:00Z"] {
        travel(&app, now)?;
        generate(&app).await;
    }

    assert!(period_of(&goal, date(2026, 10, 1)).await?.closed_at.is_some());
    assert_eq!(months().await?, [date(2026, 10, 1), date(2026, 11, 1)]);
    let bell = bell(&user).await?;
    assert_eq!(bell.len(), 1);
    assert!(bell[0].0.ends_with("MonthlySavingsGoalClosed"), "{}", bell[0].0);
    assert_eq!(bell[0].1["month"], "2026-10");

    Ok(())
}
