//! `tests/Performance/PageQueryCountTest.php` and `ApiQueryCountTest.php`: the most queries each
//! page and analytics API may run, with PHP's ceilings; `dashboard_page.rs` has the dashboard's.
//! Each is counted again as the data grows: a query per row shows, even under the ceiling.

use app::enums::{AccountType, CategoryType};
use app::models::{
    Account, AccountBalance, AutomationRule, Budget, BudgetPeriod, BudgetTransaction, Category, Label, Transaction,
    User,
};
use laravel::model::create;
use laravel::testing::prelude::*;
use laravel::time::civil::date;
use laravel::time::{Timestamp, ToSpan};

use crate::support::QueryLog;

const RANGE: &str = "from=2026-09-15&to=2026-10-15";

/// `performanceSeedUser()`, on a day in the middle of a month.
async fn seeded_user(app: &Application) -> laravel::Result<User> {
    app.travel_to("2026-10-15T12:00:00Z".parse::<Timestamp>()?);
    let user = create!(User::factory().onboarded() { currency_code: "EUR", timezone: "UTC" }).await?;
    seed(&user, 0).await?;

    Ok(user)
}

/// The rows of `performanceSeedUser()`, once more for each `round`. The later rounds add a rule and
/// a spending budget that tracks a category and a label, which PHP's ceilings leave out, and more
/// rows to the budgets and accounts already there.
async fn seed(user: &User, round: usize) -> laravel::Result<()> {
    let mut transactions = Vec::new();
    let mut categories = Vec::new();
    for index in 0..5 {
        let r#type = if index == 0 {
            CategoryType::Income
        } else {
            CategoryType::Expense
        };
        categories.push(
            create!(Category::factory() { user_id: user.id, r#type, name: format!("Category {round}.{index}") })
                .await?,
        );
    }
    let label = create!(Label::factory() { user_id: user.id, name: format!("Label {round}.0") }).await?;
    for index in 1..3 {
        create!(Label::factory() { user_id: user.id, name: format!("Label {round}.{index}") }).await?;
    }
    for index in 0..3 {
        let account = create!(Account::factory() {
            user_id: user.id,
            currency_code: "EUR",
            r#type: AccountType::Checking,
        })
        .await?;
        for day in 0..10_i8 {
            let category = &categories[usize::try_from(day)? % categories.len()];
            transactions.push(
                create!(Transaction::factory() {
                    user_id: user.id,
                    account_id: account.id,
                    category_id: category.id,
                    currency_code: "EUR",
                    amount: if category.r#type == CategoryType::Income { 5_000 } else { -1_000 },
                    transaction_date: date(2026, 10, day + 1),
                })
                .await?,
            );
        }
        for day in 0..5_i64 {
            create!(AccountBalance::factory() {
                account_id: account.id,
                balance_date: date(2026, 10, 14).checked_sub((index * 5 + day).days())?,
            })
            .await?;
        }
    }
    let budget = create!(Budget::factory().monthly() { user_id: user.id }).await?;
    create!(BudgetPeriod::factory() {
        budget_id: budget.id,
        start_date: date(2026, 10, 1),
        end_date: date(2026, 10, 31),
    })
    .await?;
    if round > 0 {
        create!(AutomationRule::factory() { user_id: user.id }).await?;
        budget.categories().attach(categories[1].id).await?;
        budget.labels().attach(label.id).await?;
        grow_existing(user, round, &transactions).await?;
    }

    Ok(())
}

/// More rows for every budget and account the user has, so the one a page shows grows too.
async fn grow_existing(user: &User, round: usize, transactions: &[Transaction]) -> laravel::Result<()> {
    let periods = BudgetPeriod::query()
        .filter(BudgetPeriod::budget.exists_where(Budget::user_id.eq(user.id)))
        .get()
        .await?;
    for period in &periods {
        for transaction in transactions {
            create!(BudgetTransaction::factory() {
                budget_period_id: period.id,
                transaction_id: transaction.id,
                amount: 1_000,
            })
            .await?;
        }
    }
    for account in Account::query().filter(Account::user_id.eq(user.id)).get().await? {
        create!(AccountBalance::factory() {
            account_id: account.id,
            balance_date: date(2026, 9, 10 + i8::try_from(round)?),
        })
        .await?;
    }

    Ok(())
}

async fn queries_of(app: &Application, user: &User, url: &str) -> laravel::Result<Vec<String>> {
    // As the next request reads them, with what the last one recorded.
    let user = user.fresh().await?.expect("the user");
    let mut request = app.get(url).acting_as(&user);
    if url.starts_with("/api/") {
        request = request.header("accept", "application/json");
    }
    let queries = QueryLog::start();
    request.await.assert_ok();

    Ok(queries.take())
}

/// The first request keeps to `ceiling`; later ones run as many queries with four times the data as
/// with twice.
async fn assert_ceiling(app: &Application, user: &User, url: &str, ceiling: usize) -> laravel::Result<()> {
    let first = queries_of(app, user, url).await?;
    assert!(first.len() <= ceiling, "{url} ran {} queries: {first:#?}", first.len());

    seed(user, 1).await?;
    let twice = queries_of(app, user, url).await?;
    seed(user, 2).await?;
    seed(user, 3).await?;
    let four_times = queries_of(app, user, url).await?;
    assert_eq!(
        four_times.len(),
        twice.len(),
        "{url} grew with the data: {four_times:#?}"
    );

    Ok(())
}

#[laravel::test]
async fn the_accounts_index_page_keeps_to_phps_query_ceiling(app: Application) -> laravel::Result<()> {
    let user = seeded_user(&app).await?;

    assert_ceiling(&app, &user, "/accounts", 22).await
}

#[laravel::test]
async fn the_transactions_page_keeps_to_phps_query_ceiling(app: Application) -> laravel::Result<()> {
    let user = seeded_user(&app).await?;

    assert_ceiling(&app, &user, "/transactions", 27).await
}

#[laravel::test]
async fn the_budgets_index_page_keeps_to_phps_query_ceiling(app: Application) -> laravel::Result<()> {
    let user = seeded_user(&app).await?;

    assert_ceiling(&app, &user, "/budgets", 28).await
}

#[laravel::test]
async fn the_cashflow_page_keeps_to_phps_query_ceiling(app: Application) -> laravel::Result<()> {
    let user = seeded_user(&app).await?;

    assert_ceiling(&app, &user, "/cashflow", 21).await
}

#[laravel::test]
async fn the_categories_settings_page_keeps_to_phps_query_ceiling(app: Application) -> laravel::Result<()> {
    let user = seeded_user(&app).await?;

    assert_ceiling(&app, &user, "/settings/categories", 21).await
}

#[laravel::test]
async fn the_labels_settings_page_keeps_to_phps_query_ceiling(app: Application) -> laravel::Result<()> {
    let user = seeded_user(&app).await?;

    assert_ceiling(&app, &user, "/settings/labels", 21).await
}

#[laravel::test]
async fn the_automation_rules_settings_page_keeps_to_phps_query_ceiling(app: Application) -> laravel::Result<()> {
    let user = seeded_user(&app).await?;

    assert_ceiling(&app, &user, "/settings/automation-rules", 21).await
}

#[laravel::test]
async fn the_account_settings_page_keeps_to_phps_query_ceiling(app: Application) -> laravel::Result<()> {
    let user = seeded_user(&app).await?;

    assert_ceiling(&app, &user, "/settings/account", 21).await
}

#[laravel::test]
async fn the_appearance_settings_page_keeps_to_phps_query_ceiling(app: Application) -> laravel::Result<()> {
    let user = seeded_user(&app).await?;

    assert_ceiling(&app, &user, "/settings/appearance", 21).await
}

#[laravel::test]
async fn the_net_worth_api_keeps_to_phps_query_ceiling(app: Application) -> laravel::Result<()> {
    let user = seeded_user(&app).await?;

    assert_ceiling(&app, &user, &format!("/api/dashboard/net-worth?{RANGE}"), 25).await
}

#[laravel::test]
async fn the_monthly_spending_api_keeps_to_phps_query_ceiling(app: Application) -> laravel::Result<()> {
    let user = seeded_user(&app).await?;

    assert_ceiling(&app, &user, &format!("/api/dashboard/monthly-spending?{RANGE}"), 12).await
}

#[laravel::test]
async fn the_top_categories_api_keeps_to_phps_query_ceiling(app: Application) -> laravel::Result<()> {
    let user = seeded_user(&app).await?;

    assert_ceiling(&app, &user, &format!("/api/dashboard/top-categories?{RANGE}"), 13).await
}

#[laravel::test]
async fn the_net_worth_evolution_api_keeps_to_phps_query_ceiling(app: Application) -> laravel::Result<()> {
    let user = seeded_user(&app).await?;

    assert_ceiling(&app, &user, &format!("/api/dashboard/net-worth-evolution?{RANGE}"), 25).await
}

#[laravel::test]
async fn the_cashflow_summary_api_keeps_to_phps_query_ceiling(app: Application) -> laravel::Result<()> {
    let user = seeded_user(&app).await?;

    assert_ceiling(&app, &user, &format!("/api/cashflow/summary?{RANGE}"), 15).await
}

#[laravel::test]
async fn the_cashflow_trend_api_keeps_to_phps_query_ceiling(app: Application) -> laravel::Result<()> {
    let user = seeded_user(&app).await?;

    assert_ceiling(&app, &user, "/api/cashflow/trend", 35).await
}

#[laravel::test]
async fn the_cashflow_breakdown_api_keeps_to_phps_query_ceiling(app: Application) -> laravel::Result<()> {
    let user = seeded_user(&app).await?;

    assert_ceiling(
        &app,
        &user,
        &format!("/api/cashflow/breakdown?type=expense&{RANGE}"),
        15,
    )
    .await
}

#[laravel::test]
async fn the_account_page_keeps_to_phps_query_ceiling(app: Application) -> laravel::Result<()> {
    let user = seeded_user(&app).await?;
    let account =
        create!(Account::factory() { user_id: user.id, currency_code: "EUR", r#type: AccountType::Checking }).await?;

    assert_ceiling(&app, &user, &format!("/accounts/{}", account.id), 23).await
}

#[laravel::test]
async fn the_budget_page_keeps_to_phps_query_ceiling(app: Application) -> laravel::Result<()> {
    let user = seeded_user(&app).await?;
    let budget = Budget::query()
        .filter(Budget::user_id.eq(user.id))
        .first()
        .await?
        .expect("the budget");

    assert_ceiling(&app, &user, &format!("/budgets/{}", budget.id), 27).await
}

/// PHP lets twelve months run as many queries as the default; here they must run the same.
#[laravel::test]
async fn the_cashflow_trend_api_runs_no_more_queries_for_more_months(app: Application) -> laravel::Result<()> {
    let user = seeded_user(&app).await?;

    let default = queries_of(&app, &user, "/api/cashflow/trend").await?;
    let year = queries_of(&app, &user, "/api/cashflow/trend?months=12").await?;
    let two = queries_of(&app, &user, "/api/cashflow/trend?months=2").await?;

    assert!(year.len() <= default.len(), "{year:#?}");
    assert_eq!(year.len(), two.len(), "{year:#?}");

    Ok(())
}
