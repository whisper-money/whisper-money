//! `ForecastDrift`, ported from `tests/Feature/Forecast/ForecastDriftTest.php`.

use app::enums::AccountType;
use app::models::{Account, ForecastItem, ForecastItemVersion, ForecastMatch, Transaction, User};
use app::services::forecast::drift;
use laravel::model::create;
use laravel::testing::prelude::*;
use laravel::time::civil::Date;
use serde_json::json;

fn day(text: &str) -> Date {
    text.parse().expect("a Y-m-d date")
}

struct World {
    user: User,
    account: Account,
    gym: ForecastItem,
}

/// `beforeEach()`: a gym of 40.00 a month, with 2.00 of tolerance.
async fn world() -> laravel::Result<World> {
    let user = create!(User::factory() {}).await?;
    let account =
        create!(Account::factory() { user_id: user.id, r#type: AccountType::Checking, currency_code: "EUR" }).await?;
    let gym = create!(ForecastItem::factory().amount(-4000) {
        user_id: user.id,
        account_id: account.id,
        anchor_date: day("2026-01-05"),
        amount_tolerance: 200,
    })
    .await?;

    Ok(World { user, account, gym })
}

/// `paidForecastOccurrence()`: a payment matched to the occurrence of `item`.
async fn paid(
    item: &ForecastItem,
    account: &Account,
    occurrence_date: &str,
    paid: i64,
    planned: i64,
) -> laravel::Result<ForecastMatch> {
    let payment = create!(Transaction::factory() {
        user_id: account.user_id,
        account_id: account.id,
        description: "RECIBO",
        transaction_date: day(occurrence_date),
        amount: paid,
        currency_code: &account.currency_code,
    })
    .await?;
    let deviation = if item.account_id == account.id {
        paid - planned
    } else {
        -paid - planned
    };

    create!(ForecastMatch::factory() {
        forecast_item_id: item.id,
        occurrence_date: day(occurrence_date),
        transaction_id: payment.id,
        deviation: deviation,
    })
    .await
}

#[laravel::test]
async fn it_suggests_updating_a_line_after_two_payments_in_a_row_beyond_its_tolerance(
    _app: Application,
) -> laravel::Result<()> {
    let world = world().await?;
    paid(&world.gym, &world.account, "2026-08-05", -4000, -4000).await?;
    paid(&world.gym, &world.account, "2026-09-05", -4500, -4000).await?;
    paid(&world.gym, &world.account, "2026-10-05", -4600, -4000).await?;

    let suggestion = drift::suggestion_for(&world.gym).await?.expect("a suggestion");

    assert_eq!(
        serde_json::to_value(&suggestion)?,
        json!({ "itemId": world.gym.id, "amount": -4600, "since": "2026-09-05" })
    );

    Ok(())
}

#[laravel::test]
async fn it_suggests_nothing_after_a_single_deviating_payment(_app: Application) -> laravel::Result<()> {
    let world = world().await?;
    paid(&world.gym, &world.account, "2026-09-05", -4000, -4000).await?;
    paid(&world.gym, &world.account, "2026-10-05", -4600, -4000).await?;

    assert!(drift::suggestion_for(&world.gym).await?.is_none());

    Ok(())
}

#[laravel::test]
async fn it_suggests_nothing_for_deviations_within_tolerance_or_in_opposite_directions(
    _app: Application,
) -> laravel::Result<()> {
    let world = world().await?;
    paid(&world.gym, &world.account, "2026-09-05", -4200, -4000).await?;
    paid(&world.gym, &world.account, "2026-10-05", -4150, -4000).await?;
    assert!(drift::suggestion_for(&world.gym).await?.is_none());

    paid(&world.gym, &world.account, "2026-11-05", -3000, -4000).await?;
    paid(&world.gym, &world.account, "2026-12-05", -5000, -4000).await?;
    assert!(drift::suggestion_for(&world.gym).await?.is_none());

    Ok(())
}

#[laravel::test]
async fn it_stops_suggesting_once_the_user_updated_the_amount(_app: Application) -> laravel::Result<()> {
    let world = world().await?;
    paid(&world.gym, &world.account, "2026-09-05", -4500, -4000).await?;
    paid(&world.gym, &world.account, "2026-10-05", -4500, -4000).await?;
    create!(ForecastItemVersion::factory() {
        forecast_item_id: world.gym.id,
        effective_from: day("2026-11-05"),
        amount: -4500,
    })
    .await?;

    assert!(drift::suggestion_for(&world.gym).await?.is_none());

    Ok(())
}

#[laravel::test]
async fn it_reads_a_transfer_from_its_sending_leg(_app: Application) -> laravel::Result<()> {
    let world = world().await?;
    let savings =
        create!(Account::factory() { user_id: world.user.id, r#type: AccountType::Savings, currency_code: "EUR" })
            .await?;
    let transfer = create!(ForecastItem::factory().amount(-30_000) {
        user_id: world.user.id,
        account_id: world.account.id,
        destination_account_id: Some(savings.id),
        anchor_date: day("2026-01-02"),
        amount_tolerance: 1000,
    })
    .await?;
    paid(&transfer, &world.account, "2026-09-02", -35_000, -30_000).await?;
    paid(&transfer, &savings, "2026-09-02", 35_000, -30_000).await?;
    paid(&transfer, &world.account, "2026-10-02", -35_000, -30_000).await?;

    let items = ForecastItem::query().get().await?;
    let suggestions = drift::suggestions(&items).await?;

    assert!(suggestions.contains_key(&transfer.id));
    assert_eq!(
        drift::suggestion_for(&transfer).await?.expect("a suggestion").amount,
        -35_000
    );

    Ok(())
}
