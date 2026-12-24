//! The achievements sweep end to end, real transactions in and medals out, and who is told:
//! ported from the in-process tests of `tests/Feature/Achievements/AchievementSweepTest.php`.

use crate::support::QueryLog;
use app::enums::{AccountType, CategoryType};
use app::jobs::drip::SendAchievementsEmailJob;
use app::models::{Account, AccountBalance, Achievement, Category, ExchangeRate, Transaction, User, UserSetting};
use app::notifications::{AchievementUnlocked, AchievementsWelcome};
use app::services::achievements::awarder;
use laravel::http::client;
use laravel::model::create;
use laravel::notification;
use laravel::queue;
use laravel::testing::prelude::*;
use laravel::time::ToSpan;
use laravel::time::civil::Date;
use serde_json::json;

async fn reader() -> laravel::Result<User> {
    create!(User::factory().onboarded() { currency_code: "EUR", locale: "en" }).await
}

async fn checking(user: &User, currency_code: &str) -> laravel::Result<Account> {
    create!(Account::factory() { user_id: user.id, currency_code, r#type: AccountType::Checking }).await
}

async fn category(user: &User, r#type: CategoryType) -> laravel::Result<Category> {
    let existing = Category::query()
        .filter(Category::user_id.eq(user.id) & Category::r#type.eq(r#type))
        .first()
        .await?;
    match existing {
        Some(category) => Ok(category),
        None => create!(Category::factory() { user_id: user.id, r#type }).await,
    }
}

/// The first day of the month `months` before this one.
fn months_ago(months: i64) -> Date {
    laravel::now().date().first_of_month().saturating_sub(months.months())
}

/// A month with money coming in and some of it set aside (`recordMonth`).
async fn record_month(user: &User, month: Date, income: i64, saved: i64) -> laravel::Result<()> {
    let account = match Account::query().filter(Account::user_id.eq(user.id)).first().await? {
        Some(account) => account,
        None => checking(user, "EUR").await?,
    };
    let day = month.first_of_month().saturating_add(4.days());

    for (r#type, amount) in [(CategoryType::Income, income), (CategoryType::Savings, -saved)] {
        let category = category(user, r#type).await?;
        create!(Transaction::factory() {
            user_id: user.id,
            account_id: account.id,
            category_id: Some(category.id),
            transaction_date: day,
            amount,
            currency_code: "EUR",
        })
        .await?;
    }

    Ok(())
}

async fn medal(user: &User, key: &str) -> laravel::Result<Option<Achievement>> {
    Achievement::query()
        .filter(Achievement::user_id.eq(user.id) & Achievement::key.eq(key))
        .first()
        .await
}

async fn medal_count(user: &User) -> laravel::Result<u64> {
    Achievement::query()
        .filter(Achievement::user_id.eq(user.id))
        .count()
        .await
}

#[laravel::test]
async fn sweep_dates_a_medal_to_the_month_it_happened(_app: Application) -> laravel::Result<()> {
    let mut user = reader().await?;
    record_month(&user, months_ago(8), 300_000, 150_000).await?;

    awarder::sweep(&mut user, true).await?;

    assert_eq!(
        medal(&user, "transactions.1").await?.unwrap().achieved_on,
        months_ago(8)
    );
    assert_eq!(medal(&user, "monthly_saving.2").await?.unwrap().value, Some(150_000));

    Ok(())
}

#[laravel::test]
async fn sweep_announces_a_backfill_once_instead_of_medal_by_medal(_app: Application) -> laravel::Result<()> {
    let notifications = notification::fake();
    let mut user = reader().await?;
    record_month(&user, months_ago(3), 300_000, 150_000).await?;

    let recorded = awarder::sweep(&mut user, true).await?;

    assert!(recorded.len() > 1);
    let welcomes = notifications.sent::<AchievementsWelcome>();
    assert_eq!(welcomes.len(), 1);
    assert_eq!(welcomes[0].notification().count, recorded.len());
    notifications.assert_not_sent::<AchievementUnlocked>();

    Ok(())
}

#[laravel::test]
async fn sweep_gives_every_later_medal_a_row_of_its_own_and_the_day_one_email(
    _app: Application,
) -> laravel::Result<()> {
    let notifications = notification::fake();
    let queue = queue::fake();
    let mut user = reader().await?;
    record_month(&user, months_ago(3), 300_000, 15_000).await?;
    awarder::sweep(&mut user, true).await?;

    record_month(&user, months_ago(2), 400_000, 260_000).await?;
    let recorded = awarder::sweep(&mut user, true).await?;

    assert!(!recorded.is_empty());
    notifications.assert_sent_times::<AchievementUnlocked>(recorded.len());
    assert_eq!(queue.pushed::<SendAchievementsEmailJob>().len(), 1);

    Ok(())
}

#[laravel::test]
async fn sweep_sends_no_email_to_a_reader_who_asked_for_none(_app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let mut user = reader().await?;
    create!(UserSetting {
        user_id: user.id,
        notify_achievements: false
    })
    .await?;
    record_month(&user, months_ago(3), 300_000, 15_000).await?;
    awarder::sweep(&mut user, true).await?;

    record_month(&user, months_ago(2), 400_000, 260_000).await?;
    assert!(!awarder::sweep(&mut user, true).await?.is_empty());

    assert!(queue.pushed::<SendAchievementsEmailJob>().is_empty());

    Ok(())
}

#[laravel::test]
async fn sweep_records_a_medal_once_however_often_it_runs(_app: Application) -> laravel::Result<()> {
    let mut user = reader().await?;
    record_month(&user, months_ago(4), 300_000, 150_000).await?;

    let first = awarder::sweep(&mut user, true).await?.len();

    assert!(awarder::sweep(&mut user, true).await?.is_empty());
    assert_eq!(medal_count(&user).await?, u64::try_from(first).unwrap());

    Ok(())
}

#[laravel::test]
async fn sweep_keeps_a_medal_after_the_money_that_earned_it_is_gone(_app: Application) -> laravel::Result<()> {
    let mut user = reader().await?;
    record_month(&user, months_ago(5), 300_000, 150_000).await?;
    awarder::sweep(&mut user, true).await?;
    let before = medal_count(&user).await?;

    Transaction::query()
        .filter(Transaction::user_id.eq(user.id))
        .delete()
        .await?;
    awarder::sweep(&mut user, true).await?;

    assert_eq!(medal_count(&user).await?, before);

    Ok(())
}

#[laravel::test]
async fn sweep_finds_nothing_for_a_reader_with_no_transactions(_app: Application) -> laravel::Result<()> {
    let mut user = reader().await?;

    assert!(awarder::sweep(&mut user, true).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn sweep_measures_a_currency_without_a_ladder_against_the_fallback(_app: Application) -> laravel::Result<()> {
    let _http = client::fake().with(
        "cdn.jsdelivr.net/*",
        json!({ "usd": { "jpy": 150.0, "eur": 0.9, "usd": 1.0 } }),
    );
    let mut user = create!(User::factory().onboarded() { currency_code: "JPY", locale: "en" }).await?;
    record_month(&user, months_ago(3), 300_000, 150_000).await?;

    awarder::sweep(&mut user, true).await?;

    assert_eq!(
        medal(&user, "monthly_saving.1")
            .await?
            .unwrap()
            .currency_code
            .as_deref(),
        Some("USD")
    );

    Ok(())
}

#[laravel::test]
async fn sweep_records_nothing_when_a_foreign_balance_cannot_be_converted(app: Application) -> laravel::Result<()> {
    let _http = client::fake()
        .with("cdn.jsdelivr.net/*", 500)
        .with("currency-api.pages.dev/*", 500);
    let user = reader().await?;
    record_month(&user, months_ago(3), 300_000, 150_000).await?;
    checking(&user, "BTC").await?;

    app.command(&format!("achievements:sweep --user={}", user.email))
        .await
        .assert_successful()
        .assert_error_output_contains("Skipped");

    assert_eq!(medal_count(&user).await?, 0);

    Ok(())
}

#[laravel::test]
async fn sweep_keeps_the_account_menu_count_in_step(_app: Application) -> laravel::Result<()> {
    let mut user = reader().await?;
    record_month(&user, months_ago(4), 300_000, 150_000).await?;

    let awarded = awarder::sweep(&mut user, true).await?;
    assert_eq!(
        usize::from(User::find(user.id).await?.unwrap().achievements_count),
        awarded.len()
    );

    Achievement::query()
        .filter(Achievement::id.eq(awarded[0].id))
        .delete()
        .await?;
    awarder::sweep(&mut user, true).await?;

    assert_eq!(
        u64::from(User::find(user.id).await?.unwrap().achievements_count),
        medal_count(&user).await?
    );

    Ok(())
}

#[laravel::test]
async fn sweep_records_a_year_of_growth_off_a_near_zero_start(_app: Application) -> laravel::Result<()> {
    let mut user = reader().await?;
    let account = checking(&user, "EUR").await?;
    record_month(&user, months_ago(13), 300_000, 150_000).await?;
    record_month(&user, months_ago(1), 300_000, 150_000).await?;
    for (months, balance) in [(13, 100), (1, 1_092_000)] {
        create!(AccountBalance::factory() {
            account_id: account.id,
            balance_date: months_ago(months).last_of_month(),
            balance,
        })
        .await?;
    }

    awarder::sweep(&mut user, true).await?;

    let growth = medal(&user, "momentum.2").await?.unwrap().percent.unwrap();
    assert_eq!(growth.to_f64(), Some(999_999.99));

    Ok(())
}

#[laravel::test]
async fn sweep_reads_a_foreign_currency_reader_from_the_first_month_a_rate_can_exist(
    app: Application,
) -> laravel::Result<()> {
    let _http = client::fake().with("*", |request: &client::Request| {
        let url = request.url().to_string();
        let day = url
            .split(['/', '@'])
            .find(|segment| segment.len() == 10 && segment.starts_with(|c: char| c.is_ascii_digit()));
        let covered = day.is_some_and(|day| &day[..7] >= "2024-03");
        if covered {
            client::response().json(json!({ "eur": { "btc": 0.00001, "eur": 1.0, "usd": 1.1 } }))
        } else {
            client::response().status(404).json(json!({}))
        }
    });
    let user = reader().await?;
    record_month(&user, Date::new(2001, 1, 1)?, 300_000, 150_000).await?;
    record_month(&user, months_ago(3), 300_000, 150_000).await?;
    checking(&user, "BTC").await?;

    app.command(&format!("achievements:sweep --user={}", user.email))
        .await
        .assert_successful()
        .assert_error_output_missing("Skipped");

    assert!(medal(&user, "monthly_saving.2").await?.is_some());
    assert_eq!(
        medal(&user, "transactions.1").await?.unwrap().achieved_on,
        months_ago(3)
    );

    Ok(())
}

// AchievementRaceTest.php. The other request's row has to land between the awarder's read of the
// medals held and its insert. Here it is there from the start under the key in capitals: the
// awarder, which compares bytes, misses it, and the unique index, which ignores case, refuses the
// insert.

async fn racing_reader(streak: u16) -> laravel::Result<User> {
    let user = create!(User::factory().onboarded() {
        visit_streak: streak,
        longest_visit_streak: streak,
        last_active_at: Some(laravel::now().timestamp()),
    })
    .await?;
    for key in ["transactions.1", "VISITS.1"] {
        create!(Achievement::factory() { user_id: user.id, space_id: user.current_space_id, key: key }).await?;
    }

    Ok(user)
}

#[laravel::test]
async fn it_leaves_the_medal_to_the_request_that_got_there_first(_app: Application) -> laravel::Result<()> {
    let notifications = notification::fake();
    let queue = queue::fake();
    let mut user = racing_reader(3).await?;

    let recorded = awarder::award_visit_runs(&mut user).await?;

    assert!(recorded.is_empty());
    assert_eq!(medal_count(&user).await?, 2);
    notifications.assert_not_sent::<AchievementUnlocked>();
    assert!(queue.pushed::<SendAchievementsEmailJob>().is_empty());

    Ok(())
}

#[laravel::test]
async fn it_still_announces_the_medal_the_other_request_did_not_take(_app: Application) -> laravel::Result<()> {
    let notifications = notification::fake();
    let queue = queue::fake();
    // A week in a row clears both the three-day rung and the seven-day one.
    let mut user = racing_reader(7).await?;

    let recorded = awarder::award_visit_runs(&mut user).await?;

    let keys: Vec<&str> = recorded.iter().map(|achievement| achievement.key.as_str()).collect();
    assert_eq!(keys, ["visits.2"]);
    notifications.assert_sent_times::<AchievementUnlocked>(1);
    assert_eq!(queue.pushed::<SendAchievementsEmailJob>().len(), 1);

    Ok(())
}

#[laravel::test]
async fn sweep_reads_the_rates_afresh_for_every_reader(app: Application) -> laravel::Result<()> {
    let readers = [reader().await?, reader().await?];
    for user in &readers {
        record_month(user, months_ago(3), 300_000, 150_000).await?;
        let foreign = checking(user, "BTC").await?;
        create!(AccountBalance::factory() { account_id: foreign.id, balance_date: months_ago(3), balance: 100_000_i64 })
            .await?;
    }
    // Every month end the sweep needs is stored, so a rate lookup is a query and never a request.
    for months in 1..=3 {
        create!(ExchangeRate::factory() {
            base_currency: "eur",
            date: months_ago(months).last_of_month(),
            rates: json!({ "btc": 0.00001, "eur": 1.0, "usd": 1.1 }),
        })
        .await?;
    }
    let queries = QueryLog::start();
    let lookups = || {
        let taken = queries.take();
        taken
            .iter()
            .filter(|sql| sql.to_lowercase().starts_with("select") && sql.contains("exchange_rates"))
            .count()
    };

    app.command(&format!(
        "achievements:sweep --user={} --quiet-notifications",
        readers[0].email
    ))
    .await
    .assert_successful();
    let one = lookups();
    app.command("achievements:sweep --quiet-notifications")
        .await
        .assert_successful();

    assert!(one > 0);
    assert_eq!(lookups(), one * 2);

    Ok(())
}
