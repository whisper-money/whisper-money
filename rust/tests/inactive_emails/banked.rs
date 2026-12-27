//! `email:inactive-banked`, its job and the recap it is written from: two weeks since the last
//! visit, to a reader still being billed with a bank connected
//! (`SendInactiveBankedEmailsCommandTest.php`).

use app::enums::{CategoryType, DripEmailType};
use app::jobs::drip::SendInactiveBankedEmailJob;
use app::mail::drip::InactiveBankedEmail;
use app::models::{Account, BankingConnection, Category, Subscription, Transaction, User, UserMailLog, UserSetting};
use app::services::while_away_recap::{self, Recap};
use laravel::mail;
use laravel::model::{create, update};
use laravel::queue;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::civil::Date;
use laravel::time::{Timestamp, ToSpan};

/// The 20th, so the month-to-date comparison has enough days behind it.
fn app_on(drip: bool) -> Application {
    let app = app::testing::configure()
        .with_env("SUBSCRIPTIONS_ENABLED", "true")
        .with_env("DRIP_EMAILS_ENABLED", if drip { "true" } else { "false" })
        .create();
    app.travel_to("2026-11-20T10:00:00Z".parse::<Timestamp>().expect("an instant"));

    app
}

fn with_drip_emails() -> Application {
    app_on(true)
}

fn without_drip_emails() -> Application {
    app_on(false)
}

fn days_ago(days: i64) -> Timestamp {
    laravel::now().timestamp() - (days * 24).hours()
}

/// `dormantBankedUser()`: onboarded, subscribed, a bank connected, last seen `days` days ago.
async fn dormant_banked_user(days: i64) -> laravel::Result<User> {
    let user = create!(User::factory().onboarded().subscribed("active") {
        last_active_at: Some(days_ago(days)),
        currency_code: "EUR",
    })
    .await?;
    create!(BankingConnection::factory() { user_id: user.id }).await?;

    Ok(user)
}

/// `syncedExpense()`: a bank-synced row of `amount` minor units on `date`, stored at `created_at`.
async fn synced_expense(
    user: &User,
    amount: i64,
    date: &str,
    category_id: Option<Uuid>,
    created_at: Option<Timestamp>,
) -> laravel::Result<Transaction> {
    let account = create!(Account::factory() { user_id: user.id, currency_code: "EUR" }).await?;

    create!(Transaction::factory().enable_banking() {
        user_id: user.id,
        account_id: account.id,
        category_id,
        amount,
        currency_code: "EUR",
        transaction_date: date.parse::<Date>().expect("a date"),
        created_at: Some(created_at.unwrap_or_else(|| laravel::now().timestamp())),
    })
    .await
}

async fn expense_category(user: &User) -> laravel::Result<Category> {
    create!(Category::factory() { user_id: user.id, r#type: CategoryType::Expense }).await
}

fn dormant_on(user: &User) -> String {
    user.last_active_at.expect("a last visit").to_string()[..10].to_owned()
}

async fn send(app: &Application, user: User) {
    let dormant_on = dormant_on(&user);
    app.job(SendInactiveBankedEmailJob { user, dormant_on })
        .await
        .assert_succeeded();
}

async fn run_command(app: &Application) {
    app.command("email:inactive-banked").await.assert_successful();
}

async fn recap_of(user: &User) -> laravel::Result<Recap> {
    while_away_recap::recap(user, user.last_active_at.expect("a last visit")).await
}

async fn fresh(user: &User) -> laravel::Result<User> {
    Ok(User::find(user.id).await?.expect("the user"))
}

#[laravel::test(app = with_drip_emails)]
async fn it_queues_the_email_for_a_pro_user_with_a_bank_who_went_quiet_two_weeks_ago(
    app: Application,
) -> laravel::Result<()> {
    let queue = queue::fake();
    let user = dormant_banked_user(14).await?;

    run_command(&app).await;

    let expected = dormant_on(&user);
    queue.assert_pushed_where::<SendInactiveBankedEmailJob>(|job| job.user.id == user.id && job.dormant_on == expected);

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_skips_users_with_no_bank_connected(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    create!(User::factory().onboarded().subscribed("active") { last_active_at: Some(days_ago(14)) }).await?;

    run_command(&app).await;

    queue.assert_not_pushed::<SendInactiveBankedEmailJob>();

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_matches_the_fourteenth_day_exactly(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    for days in [7, 13, 15] {
        dormant_banked_user(days).await?;
    }

    run_command(&app).await;

    queue.assert_not_pushed::<SendInactiveBankedEmailJob>();

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_skips_banked_users_who_never_finished_onboarding(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let user =
        create!(User::factory().not_onboarded().subscribed("active") { last_active_at: Some(days_ago(14)) }).await?;
    create!(BankingConnection::factory() { user_id: user.id }).await?;

    run_command(&app).await;

    queue.assert_not_pushed::<SendInactiveBankedEmailJob>();

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_skips_users_without_pro(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let user = create!(User::factory().onboarded() { last_active_at: Some(days_ago(14)) }).await?;
    create!(BankingConnection::factory() { user_id: user.id }).await?;

    run_command(&app).await;

    queue.assert_not_pushed::<SendInactiveBankedEmailJob>();

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_skips_users_who_already_cancelled_and_are_in_their_grace_period(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let user = dormant_banked_user(14).await?;
    let in_ten_days = laravel::now().timestamp() + 240.hours();
    update!(Subscription::query().filter(Subscription::user_id.eq(user.id)) { ends_at: Some(in_ten_days) }).await?;

    run_command(&app).await;

    queue.assert_not_pushed::<SendInactiveBankedEmailJob>();

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_includes_users_on_a_trial(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let user =
        create!(User::factory().onboarded().subscribed("trialing") { last_active_at: Some(days_ago(14)) }).await?;
    let in_five_days = laravel::now().timestamp() + 120.hours();
    update!(Subscription::query().filter(Subscription::user_id.eq(user.id)) { trial_ends_at: Some(in_five_days) })
        .await?;
    create!(BankingConnection::factory() { user_id: user.id }).await?;

    run_command(&app).await;

    queue.assert_pushed::<SendInactiveBankedEmailJob>();

    Ok(())
}

#[laravel::test(app = without_drip_emails)]
async fn it_queues_no_inactive_banked_email_when_drip_emails_are_disabled(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    dormant_banked_user(14).await?;

    let result = app.command("email:inactive-banked").await;

    result.assert_successful();
    result.assert_error_output_contains("Drip emails are disabled. Nothing to do.");
    queue.assert_not_pushed::<SendInactiveBankedEmailJob>();

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_does_not_queue_the_inactive_banked_email_again_on_a_same_day_re_run(
    app: Application,
) -> laravel::Result<()> {
    let fake = mail::fake();
    let user = dormant_banked_user(14).await?;

    run_command(&app).await;
    run_command(&app).await;

    fake.assert_queued_times::<InactiveBankedEmail>(1);
    let logs = UserMailLog::query()
        .filter(UserMailLog::user_id.eq(user.id))
        .get()
        .await?;
    assert_eq!(logs.len(), 1);
    assert_eq!(logs[0].email_type, DripEmailType::InactiveBanked);
    assert_eq!(logs[0].email_identifier, dormant_on(&user));

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_does_not_send_the_inactive_banked_email_once_the_user_has_come_back(
    app: Application,
) -> laravel::Result<()> {
    let fake = mail::fake();
    let user = dormant_banked_user(14).await?;
    let episode = dormant_on(&user);
    update!(User::query().filter(User::id.eq(user.id)) { last_active_at: Some(laravel::now().timestamp()) }).await?;

    app.job(SendInactiveBankedEmailJob {
        user: fresh(&user).await?,
        dormant_on: episode,
    })
    .await
    .assert_succeeded();

    fake.assert_nothing_sent().assert_queued_times::<InactiveBankedEmail>(0);

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_does_not_send_once_pro_has_lapsed(app: Application) -> laravel::Result<()> {
    let fake = mail::fake();
    let user = dormant_banked_user(14).await?;
    Subscription::query()
        .filter(Subscription::user_id.eq(user.id))
        .delete()
        .await?;

    send(&app, fresh(&user).await?).await;

    fake.assert_queued_times::<InactiveBankedEmail>(0);

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_does_not_send_to_a_user_who_switched_off_news_and_offers(app: Application) -> laravel::Result<()> {
    let fake = mail::fake();
    let user = dormant_banked_user(14).await?;
    create!(UserSetting::factory() { user_id: user.id, notify_marketing: false }).await?;

    send(&app, fresh(&user).await?).await;

    fake.assert_queued_times::<InactiveBankedEmail>(0);
    let logged = UserMailLog::query()
        .filter(UserMailLog::user_id.eq(user.id))
        .exists()
        .await?;
    assert!(!logged);

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_stands_down_when_another_nudge_went_out_in_the_last_few_days(app: Application) -> laravel::Result<()> {
    let fake = mail::fake();
    let user = dormant_banked_user(14).await?;
    create!(UserMailLog {
        user_id: user.id,
        email_type: DripEmailType::MonthlySummaryReminder,
        email_identifier: "2026-10",
        sent_at: days_ago(2),
    })
    .await?;

    send(&app, user).await;

    fake.assert_queued_times::<InactiveBankedEmail>(0);

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_counts_the_bank_rows_synced_since_the_last_visit_and_the_uncategorized_ones(
    _app: Application,
) -> laravel::Result<()> {
    let user = dormant_banked_user(14).await?;
    let category = expense_category(&user).await?;
    synced_expense(&user, -1000, "2026-11-15", Some(category.id), Some(days_ago(5))).await?;
    synced_expense(&user, -1000, "2026-11-16", None, Some(days_ago(4))).await?;
    synced_expense(&user, -1000, "2026-11-01", None, Some(days_ago(20))).await?;
    // A manual row in the user's currency: a foreign one would make the month-to-date comparison
    // reach for exchange rates.
    let account = create!(Account::factory() { user_id: user.id, currency_code: "EUR" }).await?;
    create!(Transaction::factory() {
        user_id: user.id,
        account_id: account.id,
        category_id: None,
        currency_code: "EUR",
    })
    .await?;

    let recap = recap_of(&user).await?;

    assert_eq!(recap.new_transactions, 2);
    assert_eq!(recap.uncategorized, 1);

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_compares_month_to_date_spending_with_the_same_days_of_last_month(_app: Application) -> laravel::Result<()> {
    let user = dormant_banked_user(14).await?;
    let category = expense_category(&user).await?;
    synced_expense(&user, -10000, "2026-10-10", Some(category.id), None).await?;
    synced_expense(&user, -50000, "2026-10-25", Some(category.id), None).await?;
    synced_expense(&user, -8000, "2026-11-10", Some(category.id), None).await?;

    assert_eq!(recap_of(&user).await?.spending_change, Some(-20.0));

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_skips_the_comparison_when_nothing_has_been_spent_yet_this_month(_app: Application) -> laravel::Result<()> {
    let user = dormant_banked_user(14).await?;
    let category = expense_category(&user).await?;
    synced_expense(&user, -10000, "2026-10-10", Some(category.id), None).await?;

    assert_eq!(recap_of(&user).await?.spending_change, None);

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_skips_the_comparison_early_in_the_month(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-11-03T10:00:00Z".parse::<Timestamp>()?);
    let user = dormant_banked_user(14).await?;

    assert_eq!(recap_of(&user).await?.spending_change, None);

    Ok(())
}

#[laravel::test(app = with_drip_emails)]
async fn it_sends_the_recap_built_from_the_user_data(app: Application) -> laravel::Result<()> {
    let fake = mail::fake();
    let user = dormant_banked_user(14).await?;
    synced_expense(&user, -1000, "2026-11-15", None, None).await?;

    send(&app, user).await;

    let queued = fake.queued::<InactiveBankedEmail>();
    assert_eq!(queued.len(), 1);
    assert_eq!(queued[0].subject(), "1 new transaction came in while you were away");
    assert!(queued[0].html().unwrap_or_default().contains("still needs a category"));

    Ok(())
}

async fn ana(locale: &str) -> laravel::Result<User> {
    create!(User::factory() { name: "Ana", locale: Some(locale.to_owned()) }).await
}

#[laravel::test]
async fn it_leads_with_what_synced_in_counts_and_percentages_only(_app: Application) -> laravel::Result<()> {
    let recap = Recap {
        new_transactions: 37,
        uncategorized: 5,
        spending_change: Some(-12.4),
    };

    let mail = mail::render(InactiveBankedEmail::new(ana("en").await?, recap)?)?;
    let html = mail.html().expect("an HTML part");

    assert_eq!(mail.subject(), "37 new transactions came in while you were away");
    for expected in [
        "While you were away, Ana",
        "37 new transactions",
        "of them still need a category",
        "12% less than by this point last month",
        "Stop receiving news and offers",
    ] {
        assert!(html.contains(expected), "no {expected}");
    }
    assert!(html.contains(&format!(
        "{}?utm_source=drip&amp;utm_medium=email&amp;utm_campaign=inactive-banked",
        laravel::url::to("/transactions")
    )));
    assert!(!html.contains('€'));

    Ok(())
}

#[laravel::test]
async fn it_points_to_the_connections_when_nothing_synced(_app: Application) -> laravel::Result<()> {
    let recap = Recap {
        new_transactions: 0,
        uncategorized: 0,
        spending_change: None,
    };

    let mail = mail::render(InactiveBankedEmail::new(ana("en").await?, recap)?)?;
    let html = mail.html().expect("an HTML part");

    assert_eq!(mail.subject(), "Nothing has synced from your bank in two weeks");
    assert!(html.contains("Your bank has gone quiet, Ana"));
    assert!(html.contains(&format!("{}?", laravel::url::to("/settings/connections"))));
    assert!(!html.contains(&format!("{}?", laravel::url::to("/transactions"))));

    Ok(())
}

#[laravel::test]
async fn it_is_written_in_the_reader_language(_app: Application) -> laravel::Result<()> {
    let recap = Recap {
        new_transactions: 1,
        uncategorized: 1,
        spending_change: Some(30.0),
    };

    let mail = mail::render(InactiveBankedEmail::new(ana("es").await?, recap)?)?;
    let html = mail.html().expect("an HTML part");

    assert_eq!(mail.subject(), "Mientras no estabas llegó 1 movimiento nuevo");
    assert!(html.contains("1 movimiento nuevo"));
    assert!(html.contains("un 30"));

    Ok(())
}
