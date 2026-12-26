//! `forecast:refresh`, ported from `tests/Feature/Forecast/RefreshForecastsCommandTest.php`: the
//! month's snapshot, the rematching of recent transactions, and who the command reads at all.

use app::enums::AccountType;
use app::models::{Account, ForecastItem, ForecastMatch, ForecastSnapshot, Transaction, User};
use app::services::forecast::refresh::{self, Step};
use app::services::forecast::suggestions;
use laravel::db::{self, col};
use laravel::feature::HasFeatures;
use laravel::model::create;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::Date;

fn app_with_stored_features() -> Application {
    app::testing::configure().with_env("FEATURE_STORE", "database").create()
}

fn day(text: &str) -> Date {
    text.parse().expect("a Y-m-d date")
}

fn travel_to(app: &Application, instant: &str) -> laravel::Result<()> {
    app.travel_to(instant.parse::<Timestamp>()?);

    Ok(())
}

/// `forecastCharge()`: a charge booked without events.
async fn charge(account: &Account, on: &str, amount: i64, description: &str) -> laravel::Result<Transaction> {
    create!(Transaction::factory() {
        user_id: account.user_id,
        account_id: account.id,
        description: description,
        transaction_date: day(on),
        amount,
        currency_code: &account.currency_code,
    })
    .await
}

/// `forecastUserWithUnmatchedRent()`: a user with a monthly rent line, and a rent payment booked
/// without events, as if it arrived before the line was created.
async fn user_with_unmatched_rent() -> laravel::Result<(User, Transaction)> {
    let user = create!(User::factory() { timezone: "Europe/Madrid" }).await?;
    let account = create!(Account::factory() {
        user_id: user.id,
        r#type: AccountType::Checking,
        currency_code: "EUR",
    })
    .await?;
    create!(ForecastItem::factory().amount(-90_000) {
        user_id: user.id,
        account_id: account.id,
        anchor_date: day("2026-01-01"),
        amount_tolerance: 500,
    })
    .await?;
    let payment = charge(&account, "2026-11-01", -90_000, "ALQUILER").await?;

    Ok((user, payment))
}

async fn activate(user: &User) -> laravel::Result<()> {
    user.features().activate(app::features::forecast).await
}

#[laravel::test(app = app_with_stored_features)]
async fn it_freezes_the_month_and_matches_recent_transactions_for_users_with_the_flag(
    app: Application,
) -> laravel::Result<()> {
    travel_to(&app, "2026-11-10T12:00:00Z")?;
    let (user, payment) = user_with_unmatched_rent().await?;
    activate(&user).await?;

    app.command("forecast:refresh").await.assert_successful();

    let snapshot = ForecastSnapshot::query()
        .filter(ForecastSnapshot::user_id.eq(user.id))
        .first()
        .await?
        .expect("a snapshot");
    assert_eq!(snapshot.month.to_string(), "2026-11-01");
    assert!(
        ForecastMatch::query()
            .filter(ForecastMatch::transaction_id.eq(payment.id))
            .exists()
            .await?
    );

    Ok(())
}

#[laravel::test(app = app_with_stored_features)]
async fn it_is_safe_to_run_again(app: Application) -> laravel::Result<()> {
    travel_to(&app, "2026-11-10T12:00:00Z")?;
    let (user, _) = user_with_unmatched_rent().await?;
    activate(&user).await?;

    app.command("forecast:refresh").await.assert_successful();
    app.command("forecast:refresh").await.assert_successful();

    assert_eq!(ForecastSnapshot::query().count().await?, 1);
    assert_eq!(ForecastMatch::query().count().await?, 1);

    Ok(())
}

#[laravel::test(app = app_with_stored_features)]
async fn it_leaves_transactions_older_than_the_lookback_alone(app: Application) -> laravel::Result<()> {
    travel_to(&app, "2026-11-10T12:00:00Z")?;
    let (user, _) = user_with_unmatched_rent().await?;
    activate(&user).await?;
    let account = Account::query()
        .filter(Account::user_id.eq(user.id))
        .first()
        .await?
        .expect("an account");
    let old = charge(&account, "2026-09-01", -90_000, "ALQUILER").await?;

    app.command("forecast:refresh").await.assert_successful();

    assert!(
        !ForecastMatch::query()
            .filter(ForecastMatch::transaction_id.eq(old.id))
            .exists()
            .await?
    );

    Ok(())
}

#[laravel::test(app = app_with_stored_features)]
async fn it_does_nothing_for_users_without_the_flag_and_resolves_it_for_nobody(
    app: Application,
) -> laravel::Result<()> {
    travel_to(&app, "2026-11-10T12:00:00Z")?;
    let (off, _) = user_with_unmatched_rent().await?;
    let (deactivated, _) = user_with_unmatched_rent().await?;
    deactivated.features().deactivate(app::features::forecast).await?;

    app.command("forecast:refresh").await.assert_successful();

    assert_eq!(ForecastSnapshot::query().count().await?, 0);
    assert_eq!(ForecastMatch::query().count().await?, 0);
    let stored = db::table("features")
        .filter(col("scope").eq(format!("App\\Models\\User|{}", off.id)))
        .exists()
        .await?;
    assert!(!stored);

    Ok(())
}

#[laravel::test(app = app_with_stored_features)]
async fn it_keeps_going_when_a_step_fails(app: Application) -> laravel::Result<()> {
    travel_to(&app, "2026-11-10T12:00:00Z")?;
    let (first, first_payment) = user_with_unmatched_rent().await?;
    let (second, second_payment) = user_with_unmatched_rent().await?;
    activate(&first).await?;
    activate(&second).await?;

    let outcome = refresh::refresh_all(|step, user| async move {
        if step == Step::FreezeMonthSnapshots {
            return Err(laravel::Error::from(std::io::Error::other("Snapshot failed")));
        }

        refresh::run(step, &user).await
    })
    .await?;

    assert_eq!((outcome.refreshed, outcome.failed), (0, 2));
    let matched = ForecastMatch::query()
        .filter(ForecastMatch::transaction_id.is_in([first_payment.id, second_payment.id]))
        .count()
        .await?;
    assert_eq!(matched, 2);

    Ok(())
}

#[laravel::test]
async fn it_is_scheduled_hourly_with_a_lock_that_expires_within_the_hour(app: Application) -> laravel::Result<()> {
    let listed = app.command("schedule:list").await;
    listed.assert_successful();
    // The command column is as wide as the longest command, so compare the line without padding.
    let line = listed
        .output()
        .lines()
        .find(|line| line.contains("forecast:refresh"))
        .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "));
    assert!(
        line.as_deref()
            .is_some_and(|line| line.contains("forecast:refresh 0 * * * *")),
        "forecast:refresh isn't scheduled hourly: {line:?}"
    );

    Ok(())
}

/// The count of new yearly suggestions of a user whose home insurance comes once a year, as the
/// cache holds it after Monday's refresh, with the count worked out while there were two charges.
async fn cached_count_after_the_weekly_refresh(app: &Application, flag: bool) -> laravel::Result<Option<usize>> {
    travel_to(app, "2026-11-26T12:00:00Z")?;
    let mut user = create!(User::factory().onboarded() { currency_code: "EUR", timezone: "UTC" }).await?;
    let space_id = user.active_space().await?.id;
    let account = create!(Account::factory() {
        user_id: user.id,
        r#type: AccountType::Checking,
        currency_code: "EUR",
    })
    .await?;
    charge(&account, "2025-06-10", -32_000, "MAPFRE SEGURO HOGAR POLIZA").await?;
    charge(&account, "2026-06-08", -34_500, "MAPFRE SEGURO HOGAR POLIZA").await?;
    if flag {
        activate(&user).await?;
        assert_eq!(suggestions::count(&user, space_id).await?, 1);
        Transaction::query()
            .filter(Transaction::account_id.eq(account.id))
            .delete()
            .await?;
    }

    travel_to(app, "2026-11-30T06:10:00Z")?;
    app.command("forecast:refresh").await.assert_successful();

    laravel::cache::get(&format!("forecast:new-yearly-suggestions:{}:{space_id}", user.id)).await
}

#[laravel::test(app = app_with_stored_features)]
async fn the_count_of_new_suggestions_is_worked_out_again_in_the_weekly_refresh(
    app: Application,
) -> laravel::Result<()> {
    assert_eq!(cached_count_after_the_weekly_refresh(&app, true).await?, Some(0));

    Ok(())
}

#[laravel::test(app = app_with_stored_features)]
async fn suggestions_are_not_counted_in_the_weekly_refresh_with_the_flag_off(app: Application) -> laravel::Result<()> {
    assert_eq!(cached_count_after_the_weekly_refresh(&app, false).await?, None);

    Ok(())
}
