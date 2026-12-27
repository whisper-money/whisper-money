//! The forecast alerts, ported from `tests/Feature/Forecast/ForecastAlertsTest.php` and the stored
//! details of `ForecastEntryCardsTest.php`: what `forecast:refresh` stores, tells and resolves.
//! The queue runs in line, so the email job has run by the time the command returns; the bell is
//! read from the `notifications` table, as the page that lists it (`NotificationFeed`) is not
//! ported yet.

use app::enums::{AccountType, ForecastAlertLevel, ForecastFrequency, ForecastItemKind};
use app::jobs::SendForecastAlertEmail;
use app::mail::ForecastAlertEmail;
use app::models::{
    Account, AccountBalance, ForecastAccountSetting, ForecastAlert, ForecastItem, SuppressedEmailAddress, User,
    UserSetting,
};
use app::services::forecast::{alert_notifier, alert_service};
use laravel::db::{self, col};
use laravel::feature::HasFeatures;
use laravel::mail;
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::time::civil::Date;
use laravel::time::{Timestamp, ToSpan};
use serde_json::{Value, json};

fn app_with_subscriptions() -> Application {
    app::testing::configure()
        .with_env("SUBSCRIPTIONS_ENABLED", "true")
        .with_env("FEATURE_STORE", "database")
        .create()
}

fn day(text: &str) -> Date {
    text.parse().expect("a Y-m-d date")
}

fn travel_to(app: &Application, instant: &str) -> laravel::Result<()> {
    app.travel_to(instant.parse::<Timestamp>()?);

    Ok(())
}

/// `alertsUser()`: a Pro user whose checking account starts November with 1.000,00 and pays 300,00
/// rent on the 15th: it drops below zero in February 2027, the fourth month of the forecast, and
/// stays there to its end (November 2027).
async fn alerts_user(pro: bool) -> laravel::Result<(User, Account)> {
    let user = if pro {
        create!(User::factory().onboarded().subscribed("active") { timezone: "Europe/Madrid", currency_code: "EUR", locale: "es" }).await?
    } else {
        create!(User::factory().onboarded() { timezone: "Europe/Madrid", currency_code: "EUR", locale: "es" }).await?
    };
    user.features().activate(app::features::forecast).await?;
    let account = create!(Account::factory() {
        user_id: user.id,
        r#type: AccountType::Checking,
        currency_code: "EUR",
        name: "Cuenta Nómina Secreta",
    })
    .await?;
    create!(AccountBalance::factory() { account_id: account.id, balance_date: day("2026-11-01"), balance: 100_000 })
        .await?;
    create!(ForecastItem::factory().amount(-30_000) {
        user_id: user.id,
        account_id: account.id,
        anchor_date: day("2026-01-15"),
    })
    .await?;

    Ok((user, account))
}

async fn one_off(user: &User, account: &Account, amount: i64, on: &str) -> laravel::Result<ForecastItem> {
    create!(ForecastItem::factory().amount(amount) {
        user_id: user.id,
        account_id: account.id,
        anchor_date: day(on),
        frequency: ForecastFrequency::Once,
        kind: ForecastItemKind::OneOff,
    })
    .await
}

async fn refresh(app: &Application) {
    app.command("forecast:refresh").await.assert_successful();
}

async fn open_alert_months(user: &User) -> laravel::Result<Vec<String>> {
    Ok(ForecastAlert::query()
        .filter(ForecastAlert::user_id.eq(user.id) & ForecastAlert::resolved_at.is_null())
        .order_by(ForecastAlert::month)
        .get()
        .await?
        .into_iter()
        .map(|alert| alert.month.strftime("%Y-%m").to_string())
        .collect())
}

async fn alerts() -> laravel::Result<Vec<ForecastAlert>> {
    ForecastAlert::query().order_by(ForecastAlert::month).get().await
}

async fn rows_of_the_bell(user: &User) -> laravel::Result<Vec<Value>> {
    let rows = db::table("notifications")
        .filter(col("notifiable_id").eq(user.id))
        .order_by("created_at")
        .pluck::<String>("data")
        .await?;

    rows.iter().map(|data| Ok(serde_json::from_str(data)?)).collect()
}

fn months_of(texts: &[&str]) -> Vec<String> {
    texts.iter().map(ToString::to_string).collect()
}

const NOVEMBER_TO_FEBRUARY: [&str; 10] = [
    "2027-02", "2027-03", "2027-04", "2027-05", "2027-06", "2027-07", "2027-08", "2027-09", "2027-10", "2027-11",
];

#[laravel::test(app = app_with_subscriptions)]
async fn it_stores_a_strong_alert_for_each_month_short_and_tells_about_them_once(
    app: Application,
) -> laravel::Result<()> {
    travel_to(&app, "2026-11-10T12:00:00Z")?;
    let fake = mail::fake();
    let (user, _) = alerts_user(true).await?;

    refresh(&app).await;

    assert_eq!(open_alert_months(&user).await?, months_of(&NOVEMBER_TO_FEBRUARY));
    let stored = alerts().await?;
    assert!(stored.iter().all(|alert| alert.level == ForecastAlertLevel::Strong));
    assert!(stored.iter().all(|alert| alert.notified_at.is_some()));
    assert_eq!(fake.sent::<ForecastAlertEmail>().len(), 1);
    fake.assert_sent_where::<ForecastAlertEmail>(|sent| {
        sent.has_to(&user.email)
            && sent.mailable().month == "2027-02"
            && sent.mailable().months_away == 3
            && !sent.mailable().below_minimum
            && sent.mailable().alert_ids.len() == 10
    });
    let bell = rows_of_the_bell(&user).await?;
    assert_eq!(bell.len(), 1);
    let mut rung: Vec<String> = bell[0]["alerts"]
        .as_array()
        .expect("alerts")
        .iter()
        .map(|id| id.as_str().expect("an id").to_owned())
        .collect();
    let mut stored_ids: Vec<String> = stored.iter().map(|alert| alert.id.to_string()).collect();
    rung.sort();
    stored_ids.sort();
    assert_eq!(rung, stored_ids);

    Ok(())
}

#[laravel::test(app = app_with_subscriptions)]
async fn it_sends_nothing_again_while_the_problem_stays(app: Application) -> laravel::Result<()> {
    travel_to(&app, "2026-11-10T12:00:00Z")?;
    let fake = mail::fake();
    let (user, _) = alerts_user(true).await?;

    refresh(&app).await;
    travel_to(&app, "2026-11-10T13:00:00Z")?;
    refresh(&app).await;

    assert_eq!(fake.sent::<ForecastAlertEmail>().len(), 1);
    assert_eq!(rows_of_the_bell(&user).await?.len(), 1);
    assert_eq!(alerts().await?.len(), 10);

    Ok(())
}

#[laravel::test(app = app_with_subscriptions)]
async fn it_resolves_an_alert_that_goes_away_and_tells_again_when_it_comes_back(
    app: Application,
) -> laravel::Result<()> {
    travel_to(&app, "2026-11-10T12:00:00Z")?;
    let fake = mail::fake();
    let (user, account) = alerts_user(true).await?;
    refresh(&app).await;

    let mut bonus = create!(ForecastItem::factory().amount(500_000) {
        user_id: user.id,
        account_id: account.id,
        anchor_date: day("2027-01-20"),
        frequency: ForecastFrequency::Once,
        kind: ForecastItemKind::OneOff,
    })
    .await?;
    refresh(&app).await;

    assert!(open_alert_months(&user).await?.is_empty());
    assert_eq!(
        ForecastAlert::query()
            .filter(ForecastAlert::resolved_at.is_not_null())
            .count()
            .await?,
        10
    );

    update!(bonus {
        archived_at: Some(laravel::now().timestamp())
    })
    .await?;
    // A week later: November's rent is behind, so February no longer falls short.
    travel_to(&app, "2026-11-18T14:00:00Z")?;
    refresh(&app).await;

    assert_eq!(open_alert_months(&user).await?.len(), 9);
    assert_eq!(alerts().await?.len(), 10);
    let first_seen: Vec<String> = ForecastAlert::query()
        .filter(ForecastAlert::resolved_at.is_null())
        .get()
        .await?
        .iter()
        .map(|alert| alert.first_seen_at.strftime("%Y-%m-%d %H:%M:%S").to_string())
        .collect();
    assert!(first_seen.iter().all(|seen| seen == "2026-11-18 14:00:00"));
    assert_eq!(fake.sent::<ForecastAlertEmail>().len(), 2);
    assert_eq!(rows_of_the_bell(&user).await?.len(), 2);

    Ok(())
}

#[laravel::test(app = app_with_subscriptions)]
async fn it_reopens_a_problem_that_flickers_back_within_a_week_without_telling_again(
    app: Application,
) -> laravel::Result<()> {
    travel_to(&app, "2026-11-10T12:00:00Z")?;
    let fake = mail::fake();
    let (user, account) = alerts_user(true).await?;
    refresh(&app).await;

    let mut bonus = create!(ForecastItem::factory().amount(500_000) {
        user_id: user.id,
        account_id: account.id,
        anchor_date: day("2027-01-20"),
        frequency: ForecastFrequency::Once,
        kind: ForecastItemKind::OneOff,
    })
    .await?;
    refresh(&app).await;
    update!(bonus {
        archived_at: Some(laravel::now().timestamp())
    })
    .await?;
    travel_to(&app, "2026-11-13T09:00:00Z")?;
    refresh(&app).await;

    assert_eq!(open_alert_months(&user).await?.len(), 10);
    let first = ForecastAlert::query().first().await?.expect("an alert");
    assert_eq!(
        first.first_seen_at.strftime("%Y-%m-%d %H:%M:%S").to_string(),
        "2026-11-10 12:00:00"
    );
    assert_eq!(fake.sent::<ForecastAlertEmail>().len(), 1);
    assert_eq!(rows_of_the_bell(&user).await?.len(), 1);

    Ok(())
}

#[laravel::test(app = app_with_subscriptions)]
async fn it_tells_about_a_month_that_turns_short_later_without_repeating_the_others(
    app: Application,
) -> laravel::Result<()> {
    travel_to(&app, "2026-11-10T12:00:00Z")?;
    let fake = mail::fake();
    let (user, account) = alerts_user(true).await?;
    refresh(&app).await;

    one_off(&user, &account, -50_000, "2027-01-03").await?;
    refresh(&app).await;

    assert_eq!(fake.sent::<ForecastAlertEmail>().len(), 2);
    fake.assert_sent_where::<ForecastAlertEmail>(|sent| {
        sent.mailable().month == "2027-01" && sent.mailable().alert_ids.len() == 1
    });

    Ok(())
}

#[laravel::test(app = app_with_subscriptions)]
async fn it_counts_only_the_month_in_progress_and_the_next_for_a_user_without_pro(
    app: Application,
) -> laravel::Result<()> {
    travel_to(&app, "2026-11-10T12:00:00Z")?;
    let fake = mail::fake();
    let (user, account) = alerts_user(false).await?;

    refresh(&app).await;

    assert!(open_alert_months(&user).await?.is_empty());
    fake.assert_nothing_sent();

    // Rent that empties the account in December, the month they can see.
    one_off(&user, &account, -80_000, "2026-12-02").await?;
    refresh(&app).await;

    assert_eq!(open_alert_months(&user).await?, months_of(&["2026-12"]));
    fake.assert_sent_where::<ForecastAlertEmail>(|sent| {
        sent.mailable().month == "2026-12" && sent.mailable().months_away == 1
    });

    Ok(())
}

#[laravel::test(app = app_with_subscriptions)]
async fn it_says_when_the_balance_stays_above_zero_but_under_the_wanted_minimum(
    app: Application,
) -> laravel::Result<()> {
    travel_to(&app, "2026-11-10T12:00:00Z")?;
    let fake = mail::fake();
    let (_, account) = alerts_user(true).await?;
    create!(ForecastAccountSetting::factory() { account_id: account.id, minimum_balance: Some(50_000) }).await?;

    refresh(&app).await;

    fake.assert_sent_where::<ForecastAlertEmail>(|sent| {
        sent.mailable().month == "2026-12" && sent.mailable().below_minimum
    });

    Ok(())
}

#[laravel::test(app = app_with_subscriptions)]
async fn it_rings_the_bell_but_sends_no_email_when_the_user_turned_the_email_off(
    app: Application,
) -> laravel::Result<()> {
    travel_to(&app, "2026-11-10T12:00:00Z")?;
    let fake = mail::fake();
    let (user, _) = alerts_user(true).await?;
    UserSetting::update_or_create(
        UserSetting::user_id.eq(user.id),
        create!(UserSetting {
            forecast_notify_email: false,
            user_id: user.id,
            ..
        }),
    )
    .await?;

    refresh(&app).await;

    fake.assert_nothing_sent();
    assert_eq!(rows_of_the_bell(&user).await?.len(), 1);
    assert!(alerts().await?.iter().all(|alert| alert.notified_at.is_some()));

    Ok(())
}

#[laravel::test(app = app_with_subscriptions)]
async fn it_sends_no_email_to_an_address_that_cannot_receive_it(app: Application) -> laravel::Result<()> {
    travel_to(&app, "2026-11-10T12:00:00Z")?;
    let fake = mail::fake();
    let (user, _) = alerts_user(true).await?;
    create!(SuppressedEmailAddress::factory() { email: user.email.clone() }).await?;

    refresh(&app).await;

    fake.assert_nothing_sent();
    assert_eq!(rows_of_the_bell(&user).await?.len(), 1);

    Ok(())
}

#[laravel::test(app = app_with_subscriptions)]
async fn it_neither_emails_nor_rings_for_a_soft_alert(app: Application) -> laravel::Result<()> {
    travel_to(&app, "2026-11-10T12:00:00Z")?;
    let fake = mail::fake();
    let (user, account) = alerts_user(true).await?;
    create!(ForecastAlert {
        user_id: user.id,
        account_id: account.id,
        month: day("2026-12-01"),
        level: ForecastAlertLevel::Soft,
        first_seen_at: laravel::now().timestamp(),
    })
    .await?;

    alert_notifier::notify_new(&user, &Default::default()).await?;

    fake.assert_nothing_sent();
    assert!(rows_of_the_bell(&user).await?.is_empty());

    Ok(())
}

#[laravel::test(app = app_with_subscriptions)]
async fn it_hands_the_alerts_back_when_the_email_gives_up_without_ringing_twice_on_the_retry(
    app: Application,
) -> laravel::Result<()> {
    travel_to(&app, "2026-11-10T12:00:00Z")?;
    let fake = mail::fake();
    let (user, _) = alerts_user(true).await?;
    refresh(&app).await;

    // Delivery that gives up for good: an address no mailer can send to.
    let email = fake.sent::<ForecastAlertEmail>()[0].mailable().clone();
    let _ = SendForecastAlertEmail {
        to_email: "not an address".to_owned(),
        to_name: user.name.clone(),
        email,
    }
    .dispatch()
    .await;

    let unclaimed = ForecastAlert::query()
        .filter(ForecastAlert::notified_at.is_null())
        .count()
        .await?;
    assert_eq!(unclaimed, 10);

    refresh(&app).await;

    assert_eq!(fake.sent::<ForecastAlertEmail>().len(), 2);
    assert_eq!(rows_of_the_bell(&user).await?.len(), 1);

    Ok(())
}

fn app_with_a_broken_queue() -> Application {
    app::testing::configure()
        .with_env("SUBSCRIPTIONS_ENABLED", "true")
        .with_env("FEATURE_STORE", "database")
        .with_env("QUEUE_CONNECTION", "database")
        .with_env("DB_QUEUE_TABLE", "no_such_jobs_table")
        .create()
}

/// `Mail::shouldReceive('to')->andThrow()`: here the email can't be queued.
#[laravel::test(app = app_with_a_broken_queue)]
async fn it_releases_the_claim_when_sending_throws(app: Application) -> laravel::Result<()> {
    travel_to(&app, "2026-11-10T12:00:00Z")?;
    let (user, _) = alerts_user(true).await?;

    assert!(alert_service::refresh(&user).await.is_err());

    let unclaimed = ForecastAlert::query()
        .filter(ForecastAlert::notified_at.is_null())
        .count()
        .await?;
    assert_eq!(unclaimed, 10);

    Ok(())
}

#[laravel::test(app = app_with_subscriptions)]
async fn it_resolves_the_open_alerts_of_a_user_who_has_no_forecast_line_left(app: Application) -> laravel::Result<()> {
    travel_to(&app, "2026-11-10T12:00:00Z")?;
    let _fake = mail::fake();
    let (user, _) = alerts_user(true).await?;
    refresh(&app).await;

    update!(ForecastItem::query().filter(ForecastItem::user_id.eq(user.id)) {
        archived_at: Some(laravel::now().timestamp()),
    })
    .await?;
    refresh(&app).await;

    assert!(open_alert_months(&user).await?.is_empty());

    Ok(())
}

#[laravel::test(app = app_with_subscriptions)]
async fn it_does_nothing_for_a_user_without_the_flag(app: Application) -> laravel::Result<()> {
    travel_to(&app, "2026-11-10T12:00:00Z")?;
    let fake = mail::fake();
    let (user, _) = alerts_user(true).await?;
    user.features().deactivate(app::features::forecast).await?;

    refresh(&app).await;

    assert!(alerts().await?.is_empty());
    assert!(rows_of_the_bell(&user).await?.is_empty());
    fake.assert_nothing_sent();

    Ok(())
}

#[laravel::test(app = app_with_subscriptions)]
async fn it_writes_no_amount_and_no_account_name_in_the_email_or_the_bell(app: Application) -> laravel::Result<()> {
    travel_to(&app, "2026-11-10T12:00:00Z")?;
    let fake = mail::fake();
    let (user, _) = alerts_user(true).await?;
    refresh(&app).await;

    let sent = fake.sent::<ForecastAlertEmail>();
    let html = sent[0].html().expect("an html part").to_owned();
    let reader = strip_markup(&html);

    assert_eq!(sent[0].subject(), "Una de tus cuentas podría quedarse corta en febrero");
    for expected in [
        "Tu previsión ha detectado un mes ajustado",
        "podría bajar de cero en",
        "febrero de 2027",
        "Faltan unos 3 meses",
    ] {
        assert!(reader.contains(expected), "{expected} in {reader}");
    }
    for expected in [
        "Ver mi previsión",
        "/forecast",
        "Gestionar avisos de previsión",
        "/settings/notifications",
    ] {
        assert!(html.contains(expected), "{expected} in the html");
    }
    let bell = rows_of_the_bell(&user).await?;
    for written in [reader, bell[0].to_string()] {
        assert!(!written.contains("Cuenta Nómina Secreta"));
        assert!(!written.contains('€'));
    }

    Ok(())
}

/// What a reader sees: the body, without its styles and head, and without its tags.
fn strip_markup(html: &str) -> String {
    let mut rest = html.to_owned();
    for section in ["style", "head"] {
        while let (Some(start), Some(end)) = (rest.find(&format!("<{section}")), rest.find(&format!("</{section}>"))) {
            rest.replace_range(start..end + section.len() + 3, "");
        }
    }
    let mut text = String::new();
    let mut in_tag = false;
    for character in rest.chars() {
        match character {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => text.push(character),
            _ => {}
        }
    }

    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[test]
fn it_is_one_of_the_hourly_refresh_steps() {
    assert!(
        app::services::forecast::refresh::HOURLY_STEPS
            .contains(&app::services::forecast::refresh::Step::EvaluateForecastAlerts)
    );
}

#[laravel::test(app = app_with_subscriptions)]
async fn it_never_raises_an_alert_for_a_credit_card_without_a_wanted_minimum_by_the_pages_rule(
    app: Application,
) -> laravel::Result<()> {
    travel_to(&app, "2026-11-10T12:00:00Z")?;
    let fake = mail::fake();
    let (_, mut account) = alerts_user(true).await?;
    update!(account {
        r#type: AccountType::CreditCard
    })
    .await?;

    refresh(&app).await;

    assert!(alerts().await?.is_empty());
    fake.assert_nothing_sent();

    Ok(())
}

/// `ForecastEntryCardsTest`'s "stored alert details": a refresh that finds the same thing writes
/// nothing, and one that finds the dip changed follows it.
#[laravel::test(app = app_with_subscriptions)]
async fn it_writes_nothing_when_a_refresh_finds_the_same_thing(app: Application) -> laravel::Result<()> {
    travel_to(&app, "2026-11-26T12:00:00Z")?;
    let (user, _) = entry_cards_user().await?;
    alert_service::refresh(&user).await?;
    let before = ForecastAlert::query().first().await?.expect("an alert").updated_at;

    app.travel_to(laravel::now().timestamp().checked_add(1.hours())?);
    alert_service::refresh(&user).await?;

    let after = ForecastAlert::query().first().await?.expect("an alert").updated_at;
    assert_eq!(before, after);

    Ok(())
}

#[laravel::test(app = app_with_subscriptions)]
async fn it_follows_the_forecast_when_the_dip_changes(app: Application) -> laravel::Result<()> {
    travel_to(&app, "2026-11-26T12:00:00Z")?;
    let (user, _) = entry_cards_user().await?;
    alert_service::refresh(&user).await?;
    update!(app::models::ForecastItemVersion::query().filter(
        app::models::ForecastItemVersion::amount.eq(-700_000)
    ) {
        amount: -680_000,
    })
    .await?;

    alert_service::refresh(&user).await?;

    let alert = ForecastAlert::query().first().await?.expect("an alert");
    assert_eq!(alert.lowest_balance, Some(-30_000));
    assert_eq!(
        alert.causes,
        Some(json!([{ "name": "Car insurance", "amount": 680_000 }]))
    );

    Ok(())
}

/// `ForecastEntryCardsTest`'s `beforeEach()`: a checking account with 1,000 on 26 Nov 2026, paid
/// 3,000 on the 1st of each month, rent of 1,900 on the 5th, and a yearly car insurance of 7,000
/// every 10 April: April 2027 is the only month it runs short.
async fn entry_cards_user() -> laravel::Result<(User, Account)> {
    let user = create!(User::factory().onboarded().paywall_seen().subscribed("active") {
        currency_code: "EUR",
        timezone: "Europe/Madrid",
    })
    .await?;
    user.features().activate(app::features::forecast).await?;
    let account = create!(Account::factory() {
        user_id: user.id,
        name: "Checking",
        r#type: AccountType::Checking,
        currency_code: "EUR",
    })
    .await?;
    create!(AccountBalance::factory() { account_id: account.id, balance_date: day("2026-11-20"), balance: 100_000 })
        .await?;
    for (name, amount, anchor, frequency) in [
        ("Salary", 300_000, "2026-01-01", ForecastFrequency::Monthly),
        ("Rent", -190_000, "2026-01-05", ForecastFrequency::Monthly),
        ("Car insurance", -700_000, "2026-04-10", ForecastFrequency::Yearly),
    ] {
        create!(ForecastItem::factory().amount(amount) {
            user_id: user.id,
            account_id: account.id,
            name: name,
            frequency: frequency,
            anchor_date: day(anchor),
        })
        .await?;
    }

    Ok((user, account))
}

/// `ForecastAccountsByTypeTest`: a projection-only account that falls below zero never stores an
/// alert, so no email, bell or dashboard card.
#[laravel::test(app = app_with_subscriptions)]
async fn it_never_stores_an_alert_for_a_projection_only_account_that_falls_below_zero(
    app: Application,
) -> laravel::Result<()> {
    travel_to(&app, "2026-11-26T12:00:00Z")?;
    let fake = mail::fake();
    let user =
        create!(User::factory().onboarded().paywall_seen().subscribed("active") { currency_code: "EUR" }).await?;
    user.features().activate(app::features::forecast).await?;
    for (name, account_type, balance) in [
        ("Checking", AccountType::Checking, 100_000),
        ("Broker", AccountType::Investment, 10_000),
    ] {
        let account = create!(Account::factory() {
            user_id: user.id,
            name: name,
            r#type: account_type,
            currency_code: "EUR",
        })
        .await?;
        create!(AccountBalance::factory() { account_id: account.id, balance_date: day("2026-11-20"), balance }).await?;
        if name == "Broker" {
            create!(ForecastItem::factory().amount(-50_000) {
                user_id: user.id,
                account_id: account.id,
                name: "Margin interest",
                anchor_date: day("2026-01-05"),
            })
            .await?;
            create!(ForecastAccountSetting::factory() { account_id: account.id, minimum_balance: Some(5_000) }).await?;
        }
    }

    refresh(&app).await;

    assert!(alerts().await?.is_empty());
    fake.assert_nothing_sent();

    Ok(())
}
