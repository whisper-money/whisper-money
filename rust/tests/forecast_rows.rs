//! The forecast plan rows (`App\Services\Forecast\ForecastPlanRows`), ported from
//! `tests/Feature/Forecast/ForecastPlanRowsTest.php`.

use std::collections::HashMap;

use app::enums::{AccountType, CategoryType, ForecastEstimateBasis, ForecastEstimateKind, ForecastFrequency};
use app::models::{Account, Category, ForecastEstimateAdjustment, ForecastItem, Transaction, User};
use app::services::forecast::plan;
use app::services::forecast::rows::{self, EstimateLine, GroupEstimates, GroupRow};
use laravel::model::create;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::civil::Date;

const PLAN_ROWS_START: &str = "2026-11-10";
const PLAN_ROWS_MONTHS: [&str; 4] = ["2026-11", "2026-12", "2027-01", "2027-02"];

fn day(text: &str) -> Date {
    text.parse().expect("a Y-m-d date")
}

fn months() -> Vec<String> {
    PLAN_ROWS_MONTHS.map(str::to_owned).to_vec()
}

struct World {
    user: User,
    account: Account,
    freelance: Category,
}

async fn charge(
    account: &Account,
    on: &str,
    amount: i64,
    description: &str,
    category: Option<&Category>,
) -> laravel::Result<Transaction> {
    create!(Transaction::factory() {
        user_id: account.user_id,
        account_id: account.id,
        category_id: category.map(|category| category.id),
        description: description,
        transaction_date: day(on),
        amount,
        currency_code: &account.currency_code,
    })
    .await
}

async fn category_named(user: &User, kind: CategoryType, name: &str) -> laravel::Result<Category> {
    create!(Category::factory() { user_id: user.id, r#type: kind, name: name }).await
}

async fn checking(user: &User) -> laravel::Result<Account> {
    create!(Account::factory() { user_id: user.id, r#type: AccountType::Checking, currency_code: "EUR" }).await
}

/// `beforeEach()`: a EUR user with a checking account and three months of Freelance income.
async fn world() -> laravel::Result<World> {
    let user = create!(User::factory() { currency_code: "EUR" }).await?;
    // The personal space is provisioned after the insert: read the row back.
    let user = User::find(user.id).await?.expect("the user");
    let account = checking(&user).await?;
    let freelance = category_named(&user, CategoryType::Income, "Freelance").await?;

    for on in ["2026-08-15", "2026-09-15", "2026-10-15"] {
        charge(&account, on, 50_000, "CLIENT INVOICE", Some(&freelance)).await?;
    }

    Ok(World {
        user,
        account,
        freelance,
    })
}

/// `$this->zeroFreelance`: the user sets Freelance to zero from `starts_on` (to `ends_on`).
async fn zero_freelance(world: &World, starts_on: &str, ends_on: Option<&str>) -> laravel::Result<()> {
    create!(ForecastEstimateAdjustment::factory() {
        user_id: world.user.id,
        account_id: world.account.id,
        category_id: world.freelance.id,
        kind: ForecastEstimateKind::Income,
        starts_on: day(starts_on),
        ends_on: ends_on.map(day),
        amount: 0,
    })
    .await?;

    Ok(())
}

async fn built(world: &World, all_accounts: bool) -> laravel::Result<rows::PlanRows> {
    let user = &world.user;
    let plan = plan::build(
        user,
        user.current_space_id.expect("a current space"),
        None,
        PLAN_ROWS_MONTHS.len() as i32,
        day(PLAN_ROWS_START),
    )
    .await?;

    if all_accounts {
        rows::build_all(user.id, &plan, &months()).await
    } else {
        rows::build(user.id, &plan, &world.account, &months()).await
    }
}

fn keyed(groups: Vec<GroupRow>) -> HashMap<String, GroupRow> {
    groups.into_iter().map(|group| (group.key.clone(), group)).collect()
}

/// `incomeGroups()`: the income groups of the plan rows, keyed by group key.
async fn income_groups(world: &World, all_accounts: bool) -> laravel::Result<HashMap<String, GroupRow>> {
    Ok(keyed(built(world, all_accounts).await?.income))
}

fn one_estimate(group: &GroupRow) -> &EstimateLine {
    match &group.estimates {
        GroupEstimates::One { estimate } => estimate.as_ref().expect("an estimate"),
        GroupEstimates::PerAccount { .. } => panic!("a single-account group"),
    }
}

fn amounts(estimate: &EstimateLine) -> Vec<(&str, i64)> {
    estimate
        .amounts
        .0
        .iter()
        .map(|(month, amount)| (month.as_str(), *amount))
        .collect()
}

#[laravel::test]
async fn forecast_plan_rows_removes_a_category_the_user_set_to_zero_in_every_month_shown(
    _app: Application,
) -> laravel::Result<()> {
    let world = world().await?;
    let key = world.freelance.id.to_string();

    assert!(income_groups(&world, false).await?.contains_key(&key));

    zero_freelance(&world, "2026-11-01", None).await?;

    assert!(!income_groups(&world, false).await?.contains_key(&key));
    assert!(!income_groups(&world, true).await?.contains_key(&key));
    assert!(
        ForecastEstimateAdjustment::query()
            .filter(ForecastEstimateAdjustment::category_id.eq(world.freelance.id))
            .exists()
            .await?
    );

    Ok(())
}

#[laravel::test]
async fn forecast_plan_rows_keeps_a_category_set_to_zero_for_only_one_month_showing_that_month_as_zero(
    _app: Application,
) -> laravel::Result<()> {
    let world = world().await?;
    zero_freelance(&world, "2026-12-01", Some("2026-12-31")).await?;

    let groups = income_groups(&world, false).await?;
    let estimate = one_estimate(&groups[&world.freelance.id.to_string()]);

    assert_eq!(estimate.basis, Some(ForecastEstimateBasis::Adjustment));
    assert_eq!(
        amounts(estimate),
        [("2026-12", 0), ("2027-01", 50_000), ("2027-02", 50_000)]
    );

    Ok(())
}

#[laravel::test]
async fn forecast_plan_rows_keeps_a_category_set_to_zero_while_it_has_lines_of_its_own(
    _app: Application,
) -> laravel::Result<()> {
    let world = world().await?;
    zero_freelance(&world, "2026-11-01", None).await?;
    create!(ForecastItem::factory().amount(80_000) {
        user_id: world.user.id,
        account_id: world.account.id,
        category_id: world.freelance.id,
        frequency: ForecastFrequency::Monthly,
        anchor_date: day("2026-11-20"),
    })
    .await?;

    let groups = income_groups(&world, false).await?;
    let group = &groups[&world.freelance.id.to_string()];

    assert_eq!(group.items.len(), 1);
    assert_eq!(
        amounts(one_estimate(group)),
        [("2026-12", 0), ("2027-01", 0), ("2027-02", 0)]
    );

    Ok(())
}

#[laravel::test]
async fn forecast_plan_rows_keeps_a_category_set_to_zero_when_money_already_moved_on_it_this_month(
    _app: Application,
) -> laravel::Result<()> {
    let world = world().await?;
    charge(
        &world.account,
        "2026-11-05",
        20_000,
        "CLIENT INVOICE",
        Some(&world.freelance),
    )
    .await?;
    zero_freelance(&world, "2026-11-01", None).await?;

    let groups = income_groups(&world, false).await?;
    let current = one_estimate(&groups[&world.freelance.id.to_string()])
        .current
        .as_ref()
        .expect("a current month");

    assert_eq!((current.spent, current.planned, current.left), (20_000, 0, 0));

    Ok(())
}

#[laravel::test]
async fn forecast_plan_rows_removes_other_income_once_the_user_set_it_to_zero(
    _app: Application,
) -> laravel::Result<()> {
    let world = world().await?;
    for on in ["2026-08-20", "2026-09-20", "2026-10-20"] {
        charge(&world.account, on, 10_000, "BIZUM RECIBIDO", None).await?;
    }

    assert!(income_groups(&world, false).await?.contains_key("other"));

    create!(ForecastEstimateAdjustment::factory() {
        user_id: world.user.id,
        account_id: world.account.id,
        category_id: None::<Uuid>,
        kind: ForecastEstimateKind::Income,
        starts_on: day("2026-11-01"),
        amount: 0,
    })
    .await?;

    assert!(!income_groups(&world, false).await?.contains_key("other"));

    Ok(())
}

#[laravel::test]
async fn forecast_plan_rows_removes_a_spend_category_the_user_set_to_zero(_app: Application) -> laravel::Result<()> {
    let world = world().await?;
    let hobbies = category_named(&world.user, CategoryType::Expense, "Hobbies").await?;
    for on in ["2026-08-05", "2026-09-05", "2026-10-05"] {
        charge(&world.account, on, -9000, "BOARD GAMES", Some(&hobbies)).await?;
    }
    let key = hobbies.id.to_string();

    assert!(keyed(built(&world, false).await?.expenses).contains_key(&key));

    create!(ForecastEstimateAdjustment::factory() {
        user_id: world.user.id,
        account_id: world.account.id,
        category_id: hobbies.id,
        kind: ForecastEstimateKind::Expense,
        starts_on: day("2026-11-01"),
        amount: 0,
    })
    .await?;

    assert!(!keyed(built(&world, false).await?.expenses).contains_key(&key));

    Ok(())
}

#[laravel::test]
async fn forecast_plan_rows_keeps_the_category_in_the_all_accounts_view_while_another_account_still_estimates_it(
    _app: Application,
) -> laravel::Result<()> {
    let world = world().await?;
    let savings = checking(&world.user).await?;
    for on in ["2026-08-15", "2026-09-15", "2026-10-15"] {
        charge(&savings, on, 30_000, "CLIENT INVOICE", Some(&world.freelance)).await?;
    }
    zero_freelance(&world, "2026-11-01", None).await?;

    let groups = income_groups(&world, true).await?;
    let GroupEstimates::PerAccount { estimates } = &groups[&world.freelance.id.to_string()].estimates else {
        panic!("a group of several accounts");
    };

    assert_eq!(estimates.len(), 1);
    assert_eq!(estimates[0].account_id, Some(savings.id));

    Ok(())
}
