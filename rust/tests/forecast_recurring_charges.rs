//! The recurring charges the user pays (`App\Services\Forecast\RecurringCharges`) and what one of
//! them cost (`RecurringChargeHistory`), ported from the in-process tests of
//! `tests/Feature/Forecast/ForecastRecurringChargesTest.php` and `RecurringChargeDetailTest.php`.
//! The tests that go through HTTP are ported with the controllers; "clears past drops and kept
//! charges when the user starts over" waits for `ForecastStartOver`, which is not ported yet.

use app::enums::{AccountType, CategoryType, ForecastFrequency};
use app::models::{
    Account, AccountBalance, Category, ForecastEstimateAdjustment, ForecastRecurringDrop, Transaction, User,
};
use app::services::forecast::plan;
use app::services::forecast::recurring::{self, RecurringCharge};
use laravel::model::create;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::Date;
use serde_json::json;

fn day(text: &str) -> Date {
    text.parse().expect("a Y-m-d date")
}

const TODAY: &str = "2026-11-26";

/// `beforeEach()`: it is 26 Nov 2026 and the user has `recurringChargesHistory()`.
struct World {
    user: User,
    space_id: Uuid,
    checking: Account,
    leisure: Category,
}

async fn world(app: &Application) -> laravel::Result<World> {
    app.travel_to("2026-11-26T12:00:00Z".parse::<Timestamp>()?);
    let user = create!(User::factory() { currency_code: "EUR" }).await?;
    // The personal space is provisioned after the insert: read the row back.
    let user = User::find(user.id).await?.expect("the user");
    let space_id = user.current_space_id.expect("a current space");
    let (checking, leisure) = recurring_charges_history(&user).await?;

    Ok(World {
        user,
        space_id,
        checking,
        leisure,
    })
}

async fn category_of(
    user: &User,
    kind: CategoryType,
    name: &str,
    parent: Option<&Category>,
) -> laravel::Result<Category> {
    create!(Category::factory() {
        user_id: user.id,
        r#type: kind,
        name: name,
        parent_id: parent.map(|parent| parent.id),
    })
    .await
}

/// `forecastCharge()` with the names the bank gives.
async fn charge(
    account: &Account,
    on: &str,
    amount: i64,
    description: &str,
    category: Option<&Category>,
    names: (Option<&str>, Option<&str>),
) -> laravel::Result<Transaction> {
    create!(Transaction::factory() {
        user_id: account.user_id,
        account_id: account.id,
        category_id: category.map(|category| category.id),
        description: description,
        transaction_date: day(on),
        amount,
        currency_code: &account.currency_code,
        creditor_name: names.0,
        debtor_name: names.1,
    })
    .await
}

/// `recurringChargesHistory()`: a checking account paying a gym (45.00) and Netflix (14.99, then
/// 15.99) every month in "Leisure", a home insurance (300.00) every quarter, and transferring 500
/// to savings every month; it is also paid a salary.
async fn recurring_charges_history(user: &User) -> laravel::Result<(Account, Category)> {
    let checking = create!(Account::factory() {
        user_id: user.id,
        name: "Checking",
        r#type: AccountType::Checking,
        currency_code: "EUR",
    })
    .await?;
    let savings = create!(Account::factory() {
        user_id: user.id,
        name: "Savings",
        r#type: AccountType::Savings,
        currency_code: "EUR",
    })
    .await?;
    create!(AccountBalance::factory() {
        account_id: checking.id,
        balance_date: day("2026-11-25"),
        balance: 500_000_i64,
    })
    .await?;

    let leisure = category_of(user, CategoryType::Expense, "Leisure", None).await?;
    let streaming = category_of(user, CategoryType::Expense, "Streaming", Some(&leisure)).await?;
    let insurance = category_of(user, CategoryType::Expense, "Insurance", None).await?;
    let salary = category_of(user, CategoryType::Income, "Salary", None).await?;
    let transfer = category_of(user, CategoryType::Transfer, "Transfer", None).await?;

    for month in [
        "2026-05", "2026-06", "2026-07", "2026-08", "2026-09", "2026-10", "2026-11",
    ] {
        let netflix = if month < "2026-10" { -1499 } else { -1599 };
        let gym = (Some("Basic Fit"), None);
        charge(&checking, &format!("{month}-02"), -4500, "GYM", Some(&leisure), gym).await?;
        let names = (Some("Netflix"), None);
        charge(
            &checking,
            &format!("{month}-05"),
            netflix,
            "NETFLIX.COM",
            Some(&streaming),
            names,
        )
        .await?;
        let payer = (None, Some("ACME"));
        charge(
            &checking,
            &format!("{month}-01"),
            250_000,
            "NOMINA",
            Some(&salary),
            payer,
        )
        .await?;
        let me = (Some("Me"), None);
        charge(
            &checking,
            &format!("{month}-10"),
            -50_000,
            "TO SAVINGS",
            Some(&transfer),
            me,
        )
        .await?;
        let from_me = (None, Some("Me"));
        charge(
            &savings,
            &format!("{month}-10"),
            50_000,
            "FROM CHECKING",
            Some(&transfer),
            from_me,
        )
        .await?;
    }

    for date in ["2026-02-12", "2026-05-12", "2026-08-12", "2026-11-12"] {
        let mapfre = (Some("Mapfre"), None);
        charge(&checking, date, -30_000, "MAPFRE HOGAR", Some(&insurance), mapfre).await?;
    }

    Ok((checking, leisure))
}

/// `recurringChargeNamed()` and `detailChargeNamed()`.
async fn charge_named(world: &World, name: &str) -> laravel::Result<RecurringCharge> {
    Ok(recurring::for_user(world.user.id, world.space_id, day(TODAY))
        .await?
        .into_iter()
        .find(|charge| charge.name == name)
        .expect("a charge by that name"))
}

/// `leisurePlanned()`.
async fn leisure_planned(world: &World, month: &str) -> laravel::Result<Option<i64>> {
    let plan = plan::build(&world.user, world.space_id, Some(&[world.checking.id]), 3, day(TODAY)).await?;

    Ok(plan
        .category_estimates
        .into_iter()
        .find(|estimate| {
            estimate.category_id == Some(world.leisure.id) && estimate.month == month && !estimate.is_income()
        })
        .and_then(|estimate| estimate.planned))
}

/// `pastNetflixDrop()`: what "I'm dropping it" left behind on Netflix before it went: next month's
/// Leisure estimate lowered by the charge, and the drop that did it.
async fn past_netflix_drop(world: &World) -> laravel::Result<ForecastRecurringDrop> {
    let adjustment = create!(ForecastEstimateAdjustment::factory() {
        user_id: world.user.id,
        account_id: world.checking.id,
        category_id: world.leisure.id,
        starts_on: day("2026-12-01"),
        ends_on: None,
        amount: 4400_i64,
    })
    .await?;

    create!(ForecastRecurringDrop::factory() {
        user_id: world.user.id,
        forecast_estimate_adjustment_id: adjustment.id,
        charge_key: charge_named(world, "Netflix").await?.key,
        reduction: 1599_i64,
        adjustment_amount: 4400_i64,
    })
    .await
}

#[laravel::test]
async fn forecast_recurring_charges_lists_the_outgoing_charges_only_the_most_expensive_a_month_first_at_the_median_of_their_last_three_charges(
    app: Application,
) -> laravel::Result<()> {
    let world = world(&app).await?;

    let charges = recurring::for_user(world.user.id, world.space_id, day(TODAY)).await?;

    let summary: Vec<_> = charges
        .iter()
        .map(|charge| {
            (
                charge.name.as_str(),
                charge.frequency,
                charge.amount,
                charge.monthly,
                charge.yearly,
            )
        })
        .collect();
    assert_eq!(
        summary,
        [
            ("Mapfre", ForecastFrequency::Quarterly, 30_000, 10_000, 120_000),
            ("Basic Fit", ForecastFrequency::Monthly, 4500, 4500, 54_000),
            ("Netflix", ForecastFrequency::Monthly, 1599, 1599, 19_188),
        ]
    );
    assert_eq!(charges[2].category_id, Some(world.leisure.id));
    assert_eq!(charges[2].last_charged_on, day("2026-11-05"));

    Ok(())
}

#[laravel::test]
async fn forecast_recurring_charges_keeps_lowering_the_forecast_by_what_a_past_drop_took_off(
    app: Application,
) -> laravel::Result<()> {
    let world = world(&app).await?;
    past_netflix_drop(&world).await?;

    assert_eq!(leisure_planned(&world, "2026-11").await?, Some(5999));
    assert_eq!(leisure_planned(&world, "2026-12").await?, Some(4400));
    assert_eq!(leisure_planned(&world, "2027-01").await?, Some(4400));

    Ok(())
}

#[laravel::test]
async fn recurring_charge_detail_takes_a_refund_linked_to_the_charge_off_what_it_cost(
    app: Application,
) -> laravel::Result<()> {
    let world = world(&app).await?;
    let netflix = charge_named(&world, "Netflix").await?;
    let first = Transaction::find(netflix.transaction_ids[0]).await?.expect("a charge");
    let account = Account::find(first.account_id).await?.expect("its account");
    let refund = charge(&account, "2026-11-20", 500, "NETFLIX.COM REFUND", None, (None, None)).await?;
    let mut with_refund = netflix.clone();
    with_refund.transaction_ids.push(refund.id);

    let history = recurring::history_of(&world.user, &with_refund).await?;

    assert_eq!(
        history["months"][11],
        json!({ "month": "2026-11", "amount": 1599 - 500, "count": 2 })
    );
    assert_eq!(history["total"], json!(10_693 - 500));
    assert_eq!(history["lastCharge"], json!(-500));
    assert_eq!(history["transactions"][0]["amount"], json!(500));

    Ok(())
}
