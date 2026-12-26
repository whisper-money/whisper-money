//! `ForecastMatcher`, ported from `tests/Feature/Forecast/ForecastMatcherTest.php`. The Forecast
//! flag stays off in these tests, so nothing matches on its own: each test calls the matcher itself.

use app::enums::{AccountType, ForecastFrequency, ForecastMatchedBy};
use app::models::{Account, ForecastItem, ForecastItemOverride, ForecastMatch, Transaction, User};
use app::services::forecast::matcher::{self, ForecastMatcher};
use laravel::model::{create, update};
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::civil::Date;
use serde_json::{Value, json};

fn day(text: &str) -> Date {
    text.parse().expect("a Y-m-d date")
}

struct World {
    user: User,
    checking: Account,
}

/// `beforeEach()`: a user with a checking account.
async fn world() -> laravel::Result<World> {
    let user = create!(User::factory() {}).await?;
    let checking = account_of(&user, AccountType::Checking).await?;

    Ok(World { user, checking })
}

async fn account_of(user: &User, kind: AccountType) -> laravel::Result<Account> {
    create!(Account::factory() { user_id: user.id, r#type: kind, currency_code: "EUR" }).await
}

/// `forecastCharge()`.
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

/// `matchToForecast()`.
async fn match_to_forecast(transaction: &Transaction) -> laravel::Result<Option<ForecastMatch>> {
    ForecastMatcher::default().rematch(transaction.id).await
}

async fn matches() -> laravel::Result<u64> {
    ForecastMatch::query().count().await
}

fn rule(keyword: &str) -> Option<Value> {
    Some(json!({ "in": [keyword, { "var": "description" }] }))
}

/// `forecastLine()`: a monthly line of `amount` from `anchor`, a 3 day window and 5.00 of tolerance.
async fn line(
    account: &Account,
    amount: i64,
    anchor: &str,
    window: u16,
    tolerance: i64,
    rules: Option<Value>,
) -> laravel::Result<ForecastItem> {
    create!(ForecastItem::factory().amount(amount) {
        user_id: account.user_id,
        account_id: account.id,
        anchor_date: day(anchor),
        date_window_days: window,
        amount_tolerance: tolerance,
        match_rules_json: rules,
    })
    .await
}

async fn plain_line(account: &Account, amount: i64, anchor: &str) -> laravel::Result<ForecastItem> {
    line(account, amount, anchor, 3, 500, None).await
}

fn occurrence_of(found: &Option<ForecastMatch>) -> String {
    found.as_ref().expect("a match").occurrence_date.to_string()
}

#[laravel::test]
async fn it_pairs_a_payment_with_its_occurrence_and_stores_the_deviation(_app: Application) -> laravel::Result<()> {
    let world = world().await?;
    let rent = line(&world.checking, -90_000, "2026-01-01", 3, 500, rule("alquiler")).await?;
    let payment = charge(
        &world.checking,
        "2026-11-02",
        -90_300,
        "TRANSFERENCIA ALQUILER NOVIEMBRE",
    )
    .await?;

    let found = match_to_forecast(&payment).await?.expect("a match");

    assert_eq!(found.forecast_item_id, rent.id);
    assert_eq!(found.occurrence_date.to_string(), "2026-11-01");
    assert_eq!(found.matched_by, ForecastMatchedBy::Auto);
    assert_eq!(found.deviation, -300);

    Ok(())
}

#[laravel::test]
async fn it_pairs_a_salary_paid_early_with_the_next_month_across_the_month_boundary(
    _app: Application,
) -> laravel::Result<()> {
    let world = world().await?;
    let salary = plain_line(&world.checking, 250_000, "2026-01-01").await?;
    let payment = charge(&world.checking, "2026-09-30", 250_000, "NOMINA").await?;

    let found = match_to_forecast(&payment).await?;

    assert_eq!(found.as_ref().expect("a match").forecast_item_id, salary.id);
    assert_eq!(occurrence_of(&found), "2026-10-01");

    Ok(())
}

#[laravel::test]
async fn it_leaves_a_payment_outside_the_date_window_unmatched(_app: Application) -> laravel::Result<()> {
    let world = world().await?;
    plain_line(&world.checking, -90_000, "2026-01-01").await?;

    let payment = charge(&world.checking, "2026-11-05", -90_000, "ALQUILER").await?;

    assert!(match_to_forecast(&payment).await?.is_none());

    Ok(())
}

#[laravel::test]
async fn it_leaves_a_payment_beyond_the_amount_tolerance_unmatched(_app: Application) -> laravel::Result<()> {
    let world = world().await?;
    line(&world.checking, -90_000, "2026-01-01", 3, 500, None).await?;

    let beyond = charge(&world.checking, "2026-11-01", -90_501, "ALQUILER").await?;
    assert!(match_to_forecast(&beyond).await?.is_none());
    let within = charge(&world.checking, "2026-12-01", -90_500, "ALQUILER").await?;
    assert!(match_to_forecast(&within).await?.is_some());

    Ok(())
}

#[laravel::test]
async fn it_leaves_a_payment_the_recognition_rule_rejects_unmatched(_app: Application) -> laravel::Result<()> {
    let world = world().await?;
    line(&world.checking, -1299, "2026-01-10", 3, 500, rule("netflix")).await?;

    let spotify = charge(&world.checking, "2026-11-10", -1299, "SPOTIFY").await?;
    assert!(match_to_forecast(&spotify).await?.is_none());
    let netflix = charge(&world.checking, "2026-11-10", -1299, "NETFLIX.COM").await?;
    assert!(match_to_forecast(&netflix).await?.is_some());

    Ok(())
}

#[laravel::test]
async fn it_ignores_lines_of_other_accounts_other_users_and_archived_lines(_app: Application) -> laravel::Result<()> {
    let world = world().await?;
    let savings = account_of(&world.user, AccountType::Savings).await?;
    plain_line(&savings, -90_000, "2026-01-01").await?;
    create!(ForecastItem::factory().amount(-90_000).archived() {
        user_id: world.user.id,
        account_id: world.checking.id,
        anchor_date: day("2026-01-01"),
        date_window_days: 3_u16,
        amount_tolerance: 500,
    })
    .await?;
    let stranger = create!(Account::factory() { currency_code: "EUR" }).await?;
    plain_line(&stranger, -90_000, "2026-01-01").await?;

    let payment = charge(&world.checking, "2026-11-01", -90_000, "ALQUILER").await?;

    assert!(match_to_forecast(&payment).await?.is_none());

    Ok(())
}

#[laravel::test]
async fn it_picks_the_closest_occurrence_when_two_lines_fit(_app: Application) -> laravel::Result<()> {
    let world = world().await?;
    plain_line(&world.checking, -5000, "2026-01-03").await?;
    let closer = plain_line(&world.checking, -5000, "2026-01-05").await?;

    let payment = charge(&world.checking, "2026-11-06", -5000, "RECIBO").await?;

    assert_eq!(
        match_to_forecast(&payment).await?.expect("a match").forecast_item_id,
        closer.id
    );

    Ok(())
}

#[laravel::test]
async fn it_breaks_a_tie_in_date_by_the_closer_amount(_app: Application) -> laravel::Result<()> {
    let world = world().await?;
    plain_line(&world.checking, -5000, "2026-01-05").await?;
    let closer = plain_line(&world.checking, -5200, "2026-01-05").await?;

    let payment = charge(&world.checking, "2026-11-05", -5150, "RECIBO").await?;

    assert_eq!(
        match_to_forecast(&payment).await?.expect("a match").forecast_item_id,
        closer.id
    );

    Ok(())
}

#[laravel::test]
async fn it_leaves_an_ambiguous_payment_for_the_user_when_two_occurrences_are_equally_close(
    _app: Application,
) -> laravel::Result<()> {
    let world = world().await?;
    plain_line(&world.checking, -5000, "2026-01-04").await?;
    plain_line(&world.checking, -5000, "2026-01-06").await?;

    let payment = charge(&world.checking, "2026-11-05", -5000, "RECIBO").await?;

    assert!(match_to_forecast(&payment).await?.is_none());
    assert_eq!(matches().await?, 0);

    Ok(())
}

#[laravel::test]
async fn it_lets_an_occurrence_take_a_single_payment_the_next_one_finding_no_free_occurrence(
    _app: Application,
) -> laravel::Result<()> {
    let world = world().await?;
    plain_line(&world.checking, -5000, "2026-01-05").await?;

    let first = charge(&world.checking, "2026-11-05", -5000, "RECIBO").await?;
    assert!(match_to_forecast(&first).await?.is_some());
    let second = charge(&world.checking, "2026-11-06", -5000, "RECIBO").await?;
    assert!(match_to_forecast(&second).await?.is_none());

    Ok(())
}

#[laravel::test]
async fn it_moves_a_second_payment_on_to_the_next_free_occurrence_its_window_reaches(
    _app: Application,
) -> laravel::Result<()> {
    let world = world().await?;
    let weekly = line(&world.checking, -5000, "2026-01-05", 20, 500, None).await?;

    let first = charge(&world.checking, "2026-11-05", -5000, "RECIBO").await?;
    let first = match_to_forecast(&first).await?;
    let second = charge(&world.checking, "2026-11-20", -5000, "RECIBO").await?;
    let second = match_to_forecast(&second).await?;

    assert_eq!(occurrence_of(&first), "2026-11-05");
    assert_eq!(second.as_ref().expect("a match").forecast_item_id, weekly.id);
    assert_eq!(occurrence_of(&second), "2026-12-05");

    Ok(())
}

#[laravel::test]
async fn it_keeps_one_match_per_transaction_when_matched_again(_app: Application) -> laravel::Result<()> {
    let world = world().await?;
    plain_line(&world.checking, -5000, "2026-01-05").await?;
    let payment = charge(&world.checking, "2026-11-05", -5000, "RECIBO").await?;

    match_to_forecast(&payment).await?;
    match_to_forecast(&payment).await?;

    let count = ForecastMatch::query()
        .filter(ForecastMatch::transaction_id.eq(payment.id))
        .count()
        .await?;
    assert_eq!(count, 1);

    Ok(())
}

#[laravel::test]
async fn it_drops_the_match_when_an_edit_takes_the_payment_out_of_the_window(_app: Application) -> laravel::Result<()> {
    let world = world().await?;
    plain_line(&world.checking, -5000, "2026-01-05").await?;
    let mut payment = charge(&world.checking, "2026-11-05", -5000, "RECIBO").await?;
    match_to_forecast(&payment).await?;

    update!(payment {
        transaction_date: day("2026-11-20")
    })
    .quietly()
    .await?;

    assert!(match_to_forecast(&payment).await?.is_none());
    assert_eq!(matches().await?, 0);

    Ok(())
}

async fn paired_by_the_user(line: &ForecastItem, payment: &Transaction) -> laravel::Result<ForecastMatch> {
    create!(ForecastMatch {
        forecast_item_id: line.id,
        occurrence_date: day("2026-11-05"),
        transaction_id: payment.id,
        matched_by: ForecastMatchedBy::User,
    })
    .await
}

#[laravel::test]
async fn it_never_replaces_a_pairing_the_user_made(_app: Application) -> laravel::Result<()> {
    let world = world().await?;
    let item = plain_line(&world.checking, -5000, "2026-01-05").await?;
    let payment = charge(&world.checking, "2026-11-25", -9999, "RECIBO").await?;
    paired_by_the_user(&item, &payment).await?;

    let found = match_to_forecast(&payment).await?.expect("the user's match");

    assert_eq!(found.matched_by, ForecastMatchedBy::User);
    assert_eq!(matches().await?, 1);

    Ok(())
}

#[laravel::test]
async fn it_matches_both_legs_of_a_transfer_the_receiving_one_by_amount_and_date(
    _app: Application,
) -> laravel::Result<()> {
    let world = world().await?;
    let savings = account_of(&world.user, AccountType::Savings).await?;
    let transfer = create!(ForecastItem::factory().amount(-30_000) {
        user_id: world.user.id,
        account_id: world.checking.id,
        destination_account_id: Some(savings.id),
        anchor_date: day("2026-01-02"),
        date_window_days: 3_u16,
        amount_tolerance: 500,
        match_rules_json: rule("traspaso"),
    })
    .await?;

    let sent = charge(&world.checking, "2026-11-02", -30_000, "TRASPASO A AHORRO").await?;
    let sent = match_to_forecast(&sent).await?.expect("the sending leg");
    let received = charge(&savings, "2026-11-03", 30_100, "INGRESO DESDE CUENTA").await?;
    let received = match_to_forecast(&received).await?.expect("the receiving leg");

    assert_eq!(sent.forecast_item_id, transfer.id);
    assert_eq!(received.forecast_item_id, transfer.id);
    assert_eq!(received.occurrence_date.to_string(), "2026-11-02");
    assert_eq!(received.deviation, -100);

    Ok(())
}

#[laravel::test]
async fn it_matches_an_occurrence_an_override_moved_under_its_scheduled_date(_app: Application) -> laravel::Result<()> {
    let world = world().await?;
    let item = plain_line(&world.checking, -5000, "2026-01-05").await?;
    create!(ForecastItemOverride::factory() {
        forecast_item_id: item.id,
        occurrence_date: day("2026-11-05"),
        moved_to: Some(day("2026-11-15")),
        amount: None::<i64>,
    })
    .await?;

    let payment = charge(&world.checking, "2026-11-15", -5000, "RECIBO").await?;

    assert_eq!(occurrence_of(&match_to_forecast(&payment).await?), "2026-11-05");

    Ok(())
}

#[laravel::test]
async fn it_matches_a_one_off_line_once(_app: Application) -> laravel::Result<()> {
    let world = world().await?;
    let once = create!(ForecastItem::factory().frequency(ForecastFrequency::Once).amount(-40_000) {
        user_id: world.user.id,
        account_id: world.checking.id,
        anchor_date: day("2026-11-20"),
        date_window_days: 5_u16,
    })
    .await?;

    let payment = charge(&world.checking, "2026-11-18", -40_000, "IBI").await?;

    assert_eq!(
        match_to_forecast(&payment).await?.expect("a match").forecast_item_id,
        once.id
    );

    Ok(())
}

#[laravel::test]
async fn it_removes_the_match_on_unmatch(_app: Application) -> laravel::Result<()> {
    let world = world().await?;
    plain_line(&world.checking, -5000, "2026-01-05").await?;
    let payment = charge(&world.checking, "2026-11-05", -5000, "RECIBO").await?;
    match_to_forecast(&payment).await?;

    matcher::unmatch(payment.id).await?;

    assert_eq!(matches().await?, 0);

    Ok(())
}

#[laravel::test]
async fn it_drops_a_pairing_the_user_made_once_the_transaction_moves_to_an_account_the_line_does_not_touch(
    _app: Application,
) -> laravel::Result<()> {
    let world = world().await?;
    let item = plain_line(&world.checking, -5000, "2026-01-05").await?;
    let mut payment = charge(&world.checking, "2026-11-05", -5000, "RECIBO").await?;
    paired_by_the_user(&item, &payment).await?;
    let other = account_of(&world.user, AccountType::Checking).await?;

    update!(payment { account_id: other.id }).quietly().await?;

    assert!(match_to_forecast(&payment).await?.is_none());
    assert_eq!(matches().await?, 0);

    Ok(())
}

#[laravel::test]
async fn it_matches_the_part_of_a_split_payment_that_pays_the_line_the_deleted_original_paying_nothing(
    _app: Application,
) -> laravel::Result<()> {
    let world = world().await?;
    plain_line(&world.checking, -90_000, "2026-01-01").await?;
    let original = charge(&world.checking, "2026-11-01", -95_000, "ALQUILER Y PARKING").await?;
    Transaction::query()
        .filter(Transaction::id.eq(original.id))
        .update()
        .deleted_at(laravel::now().timestamp())
        .await?;
    let part = |amount: i64, parent: Uuid| {
        let account = world.checking.clone();
        async move {
            create!(Transaction::factory() {
                user_id: account.user_id,
                account_id: account.id,
                description: "ALQUILER Y PARKING",
                transaction_date: day("2026-11-01"),
                amount,
                currency_code: &account.currency_code,
                split_parent_id: Some(parent),
            })
            .await
        }
    };
    let rent_part = part(-90_000, original.id).await?;
    let parking_part = part(-5000, original.id).await?;

    assert!(match_to_forecast(&original).await?.is_none());
    assert!(match_to_forecast(&rent_part).await?.is_some());
    assert!(match_to_forecast(&parking_part).await?.is_none());

    Ok(())
}
