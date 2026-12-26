//! `SpikeDetector`, ported from `tests/Feature/Forecast/SpikeDetectorTest.php`.

use app::enums::{AccountType, CategoryType};
use app::models::{Account, Category, ForecastExcludedTransaction, ForecastMatch, Transaction, User};
use app::services::forecast::spike_detector::{self, SpikeCandidate};
use laravel::model::create;
use laravel::testing::prelude::*;
use laravel::time::civil::Date;

fn day(text: &str) -> Date {
    text.parse().expect("a Y-m-d date")
}

struct World {
    user: User,
    account: Account,
    food: Category,
    groceries: Category,
}

async fn charge(
    account: &Account,
    on: &str,
    amount: i64,
    description: &str,
    category: &Category,
) -> laravel::Result<Transaction> {
    create!(Transaction::factory() {
        user_id: account.user_id,
        account_id: account.id,
        category_id: Some(category.id),
        description: description,
        transaction_date: day(on),
        amount,
        currency_code: &account.currency_code,
    })
    .await
}

async fn category(user: &User, kind: CategoryType, parent: Option<&Category>) -> laravel::Result<Category> {
    match parent {
        Some(parent) => create!(Category::factory().child_of(parent) { user_id: user.id, r#type: kind }).await,
        None => create!(Category::factory() { user_id: user.id, r#type: kind }).await,
    }
}

/// `beforeEach()`: groceries under food, four charges a month for the last six months.
async fn world() -> laravel::Result<World> {
    let user = create!(User::factory() {}).await?;
    let account =
        create!(Account::factory() { user_id: user.id, r#type: AccountType::Checking, currency_code: "EUR" }).await?;
    let food = category(&user, CategoryType::Expense, None).await?;
    let groceries = category(&user, CategoryType::Expense, Some(&food)).await?;
    for month in ["2026-05", "2026-06", "2026-07", "2026-08", "2026-09", "2026-10"] {
        for day_of_month in [3, 10, 17, 24] {
            charge(
                &account,
                &format!("{month}-{day_of_month:02}"),
                -8000 - day_of_month * 10,
                "MERCADONA",
                &groceries,
            )
            .await?;
        }
    }

    Ok(World {
        user,
        account,
        food,
        groceries,
    })
}

async fn spikes_for(user: &User) -> laravel::Result<Vec<SpikeCandidate>> {
    let space_id = user.clone().active_space().await?.id;

    spike_detector::detect(user, space_id, Some(day("2026-11-26"))).await
}

#[laravel::test]
async fn it_asks_about_a_charge_far_above_what_its_parent_category_usually_sees(
    _app: Application,
) -> laravel::Result<()> {
    let world = world().await?;
    let spike = charge(
        &world.account,
        "2026-11-20",
        -120_000,
        "EL CORTE INGLES ALIMENTACION",
        &world.groceries,
    )
    .await?;
    charge(&world.account, "2026-11-21", -9000, "MERCADONA", &world.groceries).await?;

    let spikes = spikes_for(&world.user).await?;

    assert_eq!(spikes.len(), 1);
    assert_eq!(spikes[0].transaction_id, spike.id);
    assert_eq!(spikes[0].category_id, world.food.id);
    assert_eq!(spikes[0].amount, 120_000);
    assert_eq!(spikes[0].category_monthly_median, 32_540);
    assert_eq!(spikes[0].category_p95, 8240);

    Ok(())
}

#[laravel::test]
async fn it_needs_the_charge_to_be_above_three_times_the_monthly_median_too(_app: Application) -> laravel::Result<()> {
    let world = world().await?;
    charge(&world.account, "2026-11-20", -90_000, "COMPRA GRANDE", &world.groceries).await?;

    assert!(spikes_for(&world.user).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn it_does_not_ask_about_what_was_already_answered_or_planned(_app: Application) -> laravel::Result<()> {
    let world = world().await?;
    let excluded = charge(
        &world.account,
        "2026-11-20",
        -120_000,
        "CATERING BODA",
        &world.groceries,
    )
    .await?;
    create!(ForecastExcludedTransaction::factory() { transaction_id: excluded.id }).await?;
    let matched = charge(
        &world.account,
        "2026-11-22",
        -150_000,
        "CESTA NAVIDAD",
        &world.groceries,
    )
    .await?;
    create!(ForecastMatch::factory() { transaction_id: matched.id }).await?;

    assert!(spikes_for(&world.user).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn it_does_not_judge_a_category_without_enough_history_nor_income_or_transfers(
    _app: Application,
) -> laravel::Result<()> {
    let world = world().await?;
    let travel = category(&world.user, CategoryType::Expense, None).await?;
    charge(&world.account, "2026-08-01", -5000, "RENFE", &travel).await?;
    charge(&world.account, "2026-11-20", -200_000, "VIAJE JAPON", &travel).await?;
    charge(&world.account, "2026-11-20", 300_000, "DEVOLUCION", &world.groceries).await?;
    let transfer = category(&world.user, CategoryType::Transfer, None).await?;
    charge(&world.account, "2026-11-20", -500_000, "TRASPASO", &transfer).await?;

    assert!(spikes_for(&world.user).await?.is_empty());

    Ok(())
}
