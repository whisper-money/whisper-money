//! `POST /forecast/alerts/{alert}/snooze` and the dashboard's forecast card, as
//! `tests/Feature/Forecast/ForecastEntryCardsTest.php` has them.

use app::enums::{AccountType, ForecastAlertLevel};
use app::models::{Account, AccountBalance, ForecastAlert, User};
use laravel::feature::HasFeatures;
use laravel::model::create;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::Date;
use serde_json::{Value, json};

fn app_with_subscriptions() -> Application {
    app::testing::configure()
        .with_env("SUBSCRIPTIONS_ENABLED", "true")
        .create()
}

fn day(text: &str) -> Date {
    text.parse().expect("a Y-m-d date")
}

/// `beforeEach()`: a Pro user on 26 November 2026 with a checking account.
async fn world(app: &Application) -> laravel::Result<(User, Account)> {
    app.travel_to("2026-11-26T12:00:00Z".parse::<Timestamp>()?);
    let user = create!(User::factory().onboarded().paywall_seen().subscribed("active") {
        currency_code: "EUR",
        timezone: "Europe/Madrid",
    })
    .await?;
    user.features().activate(app::features::forecast).await?;
    let account = account_of(&user, "Checking").await?;

    Ok((user, account))
}

async fn account_of(user: &User, name: &str) -> laravel::Result<Account> {
    let account = create!(Account::factory() {
        user_id: user.id,
        name: name,
        r#type: AccountType::Checking,
        currency_code: "EUR",
    })
    .await?;
    create!(AccountBalance::factory() { account_id: account.id, balance_date: day("2026-11-20"), balance: 100_000 })
        .await?;

    Ok(account)
}

/// `entryCardsAlert()`.
async fn alert_in(user: &User, account: &Account, month: &str) -> laravel::Result<ForecastAlert> {
    create!(ForecastAlert {
        user_id: user.id,
        account_id: account.id,
        month: day(&format!("{month}-01")),
        level: ForecastAlertLevel::Strong,
        first_seen_at: laravel::now().timestamp(),
        lowest_balance: Some(-15_500),
        lowest_on: Some(day(&format!("{month}-27"))),
        causes: Some(json!([{ "name": "Car insurance", "amount": 70_000 }])),
    })
    .await
}

async fn reload(alert: &ForecastAlert) -> laravel::Result<ForecastAlert> {
    Ok(ForecastAlert::find(alert.id).await?.expect("the alert"))
}

/// The dashboard's forecast warning, as the page receives it.
async fn dashboard_alert(app: &Application, user: &User) -> Value {
    let page = app.get("/dashboard").acting_as(user).await.assert_ok().assert_inertia();

    page.prop("forecastAlert").cloned().expect("the prop is sent")
}

#[laravel::test(app = app_with_subscriptions)]
async fn snoozing_hides_the_accounts_problem_from_that_month_on_until_the_first_of_the_month_before(
    app: Application,
) -> laravel::Result<()> {
    let (user, account) = world(&app).await?;
    let april = alert_in(&user, &account, "2027-04").await?;
    let may = alert_in(&user, &account, "2027-05").await?;
    let march = alert_in(&user, &account, "2027-03").await?;

    app.post(format!("/forecast/alerts/{}/snooze", april.id))
        .acting_as(&user)
        .await
        .assert_no_content();

    assert_eq!(reload(&april).await?.snoozed_until, Some(day("2027-03-01")));
    assert_eq!(reload(&may).await?.snoozed_until, Some(day("2027-03-01")));
    assert_eq!(reload(&march).await?.snoozed_until, None);
    assert_eq!(dashboard_alert(&app, &user).await["month"], "2027-03");

    Ok(())
}

#[laravel::test(app = app_with_subscriptions)]
async fn snoozing_is_refused_when_the_reminder_would_already_be_due(app: Application) -> laravel::Result<()> {
    let (user, account) = world(&app).await?;
    let alert = alert_in(&user, &account, "2026-12").await?;

    app.post(format!("/forecast/alerts/{}/snooze", alert.id))
        .acting_as(&user)
        .await
        .assert_unprocessable();

    assert_eq!(reload(&alert).await?.snoozed_until, None);

    Ok(())
}

#[laravel::test(app = app_with_subscriptions)]
async fn snoozing_is_refused_for_another_users_alert(app: Application) -> laravel::Result<()> {
    let (user, account) = world(&app).await?;
    let other = create!(User::factory().onboarded().paywall_seen() {}).await?;
    other.features().activate(app::features::forecast).await?;
    let alert = alert_in(&user, &account, "2027-04").await?;

    app.post(format!("/forecast/alerts/{}/snooze", alert.id))
        .acting_as(&other)
        .await
        .assert_forbidden();

    assert_eq!(reload(&alert).await?.snoozed_until, None);

    Ok(())
}

#[laravel::test(app = app_with_subscriptions)]
async fn snoozing_does_not_exist_without_the_flag(app: Application) -> laravel::Result<()> {
    let (user, account) = world(&app).await?;
    user.features().deactivate(app::features::forecast).await?;
    let alert = alert_in(&user, &account, "2027-04").await?;

    app.post(format!("/forecast/alerts/{}/snooze", alert.id))
        .acting_as(&user)
        .await
        .assert_not_found();

    Ok(())
}
