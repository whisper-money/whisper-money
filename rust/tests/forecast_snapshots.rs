//! `ForecastSnapshotService`, ported from `tests/Feature/Forecast/ForecastSnapshotServiceTest.php`.

use app::enums::{AccountType, CategoryType};
use app::models::{Account, Category, ForecastItem, ForecastSnapshot, Space, Transaction, User};
use app::services::forecast::snapshots;
use laravel::model::create;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::Date;
use serde_json::json;

fn day(text: &str) -> Date {
    text.parse().expect("a Y-m-d date")
}

struct World {
    user: User,
    account: Account,
    food: Category,
    rent: ForecastItem,
}

async fn charge(account: &Account, on: &str, amount: i64, category: &Category) -> laravel::Result<Transaction> {
    create!(Transaction::factory() {
        user_id: account.user_id,
        account_id: account.id,
        category_id: Some(category.id),
        description: "MERCADONA",
        transaction_date: day(on),
        amount,
        currency_code: &account.currency_code,
    })
    .await
}

/// `beforeEach()`: a Madrid user with a rent line and three months of groceries.
async fn world() -> laravel::Result<World> {
    let user = create!(User::factory() { timezone: Some("Europe/Madrid") }).await?;
    let user = User::find(user.id).await?.expect("the user");
    let account =
        create!(Account::factory() { user_id: user.id, r#type: AccountType::Checking, currency_code: "EUR" }).await?;
    let food = create!(Category::factory() { user_id: user.id, r#type: CategoryType::Expense }).await?;
    let rent = create!(ForecastItem::factory().amount(-90_000) {
        user_id: user.id,
        account_id: account.id,
        anchor_date: day("2026-01-01"),
    })
    .await?;
    for date in ["2026-08-10", "2026-09-10", "2026-10-10"] {
        charge(&account, date, -20_000, &food).await?;
    }

    Ok(World {
        user,
        account,
        food,
        rent,
    })
}

fn travel_to(app: &Application, instant: &str) -> laravel::Result<()> {
    app.travel_to(instant.parse::<Timestamp>()?);

    Ok(())
}

#[laravel::test]
async fn it_freezes_the_occurrences_and_estimated_rest_of_the_month_as_it_opens(
    app: Application,
) -> laravel::Result<()> {
    let world = world().await?;
    travel_to(&app, "2026-11-01T08:00:00Z")?;

    let frozen = snapshots::freeze_current_month(&world.user).await?;

    assert_eq!(frozen.len(), 1);
    let snapshot = &frozen[0];
    assert_eq!(snapshot.month.to_string(), "2026-11-01");
    assert_eq!(snapshot.space_id, world.user.current_space_id);
    assert_eq!(snapshot.payload["month"], "2026-11");
    assert_eq!(
        snapshot.payload["occurrences"],
        json!([{
            "itemId": world.rent.id,
            "accountId": world.account.id,
            "destinationAccountId": null,
            "date": "2026-11-01",
            "occurrenceDate": "2026-11-01",
            "amount": -90_000,
        }])
    );
    assert_eq!(
        snapshot.payload["estimates"],
        json!([{
            "accountId": world.account.id,
            "categoryId": world.food.id,
            "kind": "expense",
            "amount": 20_000,
            "basis": "median",
        }])
    );

    Ok(())
}

#[laravel::test]
async fn it_is_idempotent_a_frozen_month_is_never_rewritten(app: Application) -> laravel::Result<()> {
    let world = world().await?;
    travel_to(&app, "2026-11-01T08:00:00Z")?;
    let first = snapshots::freeze_current_month(&world.user).await?.remove(0);

    charge(&world.account, "2026-10-20", -500_000, &world.food).await?;
    travel_to(&app, "2026-11-15T08:00:00Z")?;
    let again = snapshots::freeze_current_month(&world.user).await?.remove(0);

    assert_eq!(again.id, first.id);
    assert_eq!(again.payload, first.payload);
    assert_eq!(ForecastSnapshot::query().count().await?, 1);

    Ok(())
}

#[laravel::test]
async fn it_opens_the_month_on_the_owners_clock_not_the_servers(app: Application) -> laravel::Result<()> {
    let world = world().await?;
    // 31 October 23:30 UTC is already 1 November in Madrid.
    travel_to(&app, "2026-10-31T23:30:00Z")?;

    let madrid = snapshots::freeze_current_month(&world.user).await?.remove(0);
    assert_eq!(madrid.month.to_string(), "2026-11-01");

    let buenos_aires = create!(User::factory() { timezone: Some("America/Argentina/Buenos_Aires") }).await?;
    let buenos_aires = User::find(buenos_aires.id).await?.expect("the user");
    create!(Account::factory() { user_id: buenos_aires.id, r#type: AccountType::Checking, currency_code: "EUR" })
        .await?;

    // ...and still 31 October in Buenos Aires.
    let frozen = snapshots::freeze_current_month(&buenos_aires).await?.remove(0);
    assert_eq!(frozen.month.to_string(), "2026-10-01");

    Ok(())
}

#[laravel::test]
async fn it_freezes_one_snapshot_per_space_the_owner_holds_accounts_in(app: Application) -> laravel::Result<()> {
    let world = world().await?;
    travel_to(&app, "2026-11-01T08:00:00Z")?;
    let shared = create!(Space::factory() { owner_id: world.user.id }).await?;
    create!(Account::factory() {
        user_id: world.user.id,
        r#type: AccountType::Checking,
        space_id: Some(shared.id),
        currency_code: "EUR",
    })
    .await?;

    let frozen = snapshots::freeze_current_month(&world.user).await?;

    let mut spaces: Vec<Uuid> = frozen.iter().filter_map(|snapshot| snapshot.space_id).collect();
    spaces.sort_unstable();
    let mut expected = vec![world.user.current_space_id.expect("a current space"), shared.id];
    expected.sort_unstable();
    assert_eq!(spaces, expected);

    Ok(())
}
