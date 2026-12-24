//! The forecast plan builder (`App\Services\Forecast`): `EstimateTiming`, `TransferPairer`,
//! `EstimateCalculator`, `TransferEstimator`, `ForecastPlanBuilder` and the accounts it covers,
//! ported from `tests/Feature/Forecast/*Test.php` and `tests/Unit/Services/Forecast/EstimateTimingTest.php`.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicUsize, Ordering};

use app::enums::{
    AccountType, CategoryType, ForecastAlertLevel, ForecastEstimateBasis, ForecastEstimateKind, ForecastFrequency,
};
use app::models::{
    Account, AccountBalance, Budget, BudgetPeriod, Category, ForecastAccountSetting, ForecastEstimateAdjustment,
    ForecastExcludedTransaction, ForecastItem, ForecastMatch, Label, Transaction, User,
};
use app::services::forecast::alerts;
use app::services::forecast::estimates::CategoryEstimate;
use app::services::forecast::plan::{self, ForecastPlan};
use app::services::forecast::projector::{self, ProjectedMonth, ProjectionInput};
use app::services::forecast::timing::{self, ByMonthAndDay};
use app::services::forecast::transfers::{self, TransferEstimate, TransferLeg};
use laravel::model::{create, update};
use laravel::numeric::Decimal;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::Date;

fn day(text: &str) -> Date {
    text.parse().expect("a Y-m-d date")
}

// ---------------------------------------------------------------------------------------------
// EstimateTiming
// ---------------------------------------------------------------------------------------------

fn timing_months() -> Vec<String> {
    ["2026-08", "2026-09", "2026-10"].map(str::to_owned).to_vec()
}

fn by_month_and_day(months: &[(&str, &[(i8, i64)])]) -> ByMonthAndDay {
    months
        .iter()
        .map(|(month, days)| ((*month).to_owned(), days.to_vec()))
        .collect::<BTreeMap<_, _>>()
}

#[test]
fn estimate_timing_lands_income_on_the_median_of_the_days_most_of_each_months_income_came_in() {
    let days = by_month_and_day(&[
        ("2026-08", &[(22, 250_000), (3, 1000)]),
        ("2026-09", &[(29, 250_000)]),
        ("2026-10", &[(27, 250_000), (28, 50_000)]),
    ]);

    assert_eq!(timing::income_day(&days, &timing_months()), Some(27));
}

#[test]
fn estimate_timing_takes_the_lower_middle_day_of_two_paydays_and_has_no_day_without_income() {
    let months = timing_months();

    assert_eq!(
        timing::income_day(
            &by_month_and_day(&[("2026-09", &[(25, 100)]), ("2026-10", &[(28, 100)])]),
            &months
        ),
        Some(26)
    );
    assert_eq!(
        timing::income_day(&by_month_and_day(&[("2026-10", &[(28, -100)])]), &months),
        None
    );
    assert_eq!(timing::income_day(&ByMonthAndDay::new(), &[]), None);
}

#[test]
fn estimate_timing_weighs_each_day_of_the_month_by_its_share_of_the_spend_adding_up_exactly() {
    let profile = timing::expense_profile(
        &by_month_and_day(&[
            ("2026-08", &[(1, 10_000), (15, 10_000)]),
            ("2026-09", &[(1, 10_000), (31, 3333)]),
            ("2026-10", &[(15, -5000)]),
        ]),
        &timing_months(),
    )
    .expect("a profile");

    assert_eq!(profile.len(), 31);
    assert_eq!(profile.iter().sum::<i64>(), 10_000);
    assert_eq!(profile[0], 7060);
    assert_eq!(profile[14], 1764);
    assert_eq!(profile[30], 1176);
}

#[test]
fn estimate_timing_spreads_spend_evenly_with_fewer_than_two_months_of_history_or_nothing_spent() {
    assert_eq!(
        timing::expense_profile(&by_month_and_day(&[("2026-10", &[(5, 1000)])]), &["2026-10".to_owned()]),
        None
    );
    assert_eq!(
        timing::expense_profile(&by_month_and_day(&[("2026-10", &[(5, -1000)])]), &timing_months()),
        None
    );
}

// ---------------------------------------------------------------------------------------------
// Shared helpers
// ---------------------------------------------------------------------------------------------

async fn user_in_eur() -> laravel::Result<User> {
    let user = create!(User::factory() { currency_code: "EUR" }).await?;

    // The personal space is provisioned after the insert: read the row back.
    Ok(User::find(user.id).await?.expect("the user"))
}

fn space_of(user: &User) -> Uuid {
    user.current_space_id.expect("a current space")
}

async fn account_of(user: &User, kind: AccountType, name: &str) -> laravel::Result<Account> {
    create!(Account::factory() {
        user_id: user.id,
        r#type: kind,
        name: name,
        currency_code: "EUR",
    })
    .await
}

async fn checking(user: &User) -> laravel::Result<Account> {
    create!(Account::factory() { user_id: user.id, r#type: AccountType::Checking, currency_code: "EUR" }).await
}

async fn savings(user: &User) -> laravel::Result<Account> {
    create!(Account::factory() { user_id: user.id, r#type: AccountType::Savings, currency_code: "EUR" }).await
}

async fn balance_on(account: &Account, on: &str, balance: i64) -> laravel::Result<()> {
    create!(AccountBalance::factory() {
        account_id: account.id,
        balance_date: day(on),
        balance,
    })
    .await?;

    Ok(())
}

/// `forecastCharge()`: a transaction of the account's owner, in the account's currency.
async fn charge(
    account: &Account,
    on: &str,
    amount: i64,
    description: &str,
    category: Option<&Category>,
) -> laravel::Result<Transaction> {
    charge_in(account, on, amount, description, category, &account.currency_code).await
}

async fn charge_in(
    account: &Account,
    on: &str,
    amount: i64,
    description: &str,
    category: Option<&Category>,
    currency: &str,
) -> laravel::Result<Transaction> {
    create!(Transaction::factory() {
        user_id: account.user_id,
        account_id: account.id,
        category_id: category.map(|category| category.id),
        description: description,
        transaction_date: day(on),
        amount,
        currency_code: currency,
    })
    .await
}

async fn category_of(
    user: &User,
    kind: CategoryType,
    parent: Option<&Category>,
    name: Option<&str>,
) -> laravel::Result<Category> {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let name = name.map_or_else(
        || format!("Category {}", NEXT.fetch_add(1, Ordering::Relaxed)),
        str::to_owned,
    );

    match parent {
        Some(parent) => {
            create!(Category::factory().child_of(parent) { user_id: user.id, r#type: kind, name: name }).await
        }
        None => create!(Category::factory() { user_id: user.id, r#type: kind, name: name }).await,
    }
}

async fn expense_category(user: &User, parent: Option<&Category>) -> laravel::Result<Category> {
    category_of(user, CategoryType::Expense, parent, None).await
}

async fn named_expense_category(user: &User, name: &str) -> laravel::Result<Category> {
    category_of(user, CategoryType::Expense, None, Some(name)).await
}

async fn income_category(user: &User, parent: Option<&Category>) -> laravel::Result<Category> {
    category_of(user, CategoryType::Income, parent, None).await
}

async fn named_income_category(user: &User, name: &str) -> laravel::Result<Category> {
    category_of(user, CategoryType::Income, None, Some(name)).await
}

async fn line(
    user: &User,
    account: &Account,
    amount: i64,
    anchor: &str,
    frequency: ForecastFrequency,
    category: Option<&Category>,
) -> laravel::Result<ForecastItem> {
    create!(ForecastItem::factory().amount(amount) {
        user_id: user.id,
        account_id: account.id,
        category_id: category.map(|category| category.id),
        frequency,
        anchor_date: day(anchor),
    })
    .await
}

// ---------------------------------------------------------------------------------------------
// TransferPairer
// ---------------------------------------------------------------------------------------------

struct PairerWorld {
    user: User,
    checking: Account,
    savings: Account,
}

async fn pairer_world() -> laravel::Result<PairerWorld> {
    let user = user_in_eur().await?;
    let checking = checking(&user).await?;
    let savings = savings(&user).await?;

    Ok(PairerWorld {
        user,
        checking,
        savings,
    })
}

/// `pairLegs()`: the legs among the transactions, read back with their category and account.
async fn pair_legs(transactions: &[&Transaction]) -> laravel::Result<HashMap<Uuid, TransferLeg>> {
    let ids: Vec<Uuid> = transactions.iter().map(|transaction| transaction.id).collect();
    let loaded = Transaction::query()
        .filter(Transaction::id.is_in(ids))
        .with(Transaction::category)
        .with(Transaction::account)
        .get()
        .await?;

    Ok(transfers::pair(&loaded))
}

#[laravel::test]
async fn transfer_pairer_pairs_opposite_amounts_between_two_of_the_users_accounts_within_two_days(
    _app: Application,
) -> laravel::Result<()> {
    let world = pairer_world().await?;
    let out = charge(&world.checking, "2026-10-05", -50_000, "TRASPASO", None).await?;
    let incoming = charge(&world.savings, "2026-10-07", 50_000, "TRASPASO RECIBIDO", None).await?;

    let legs = pair_legs(&[&out, &incoming]).await?;

    assert_eq!(
        legs[&out.id],
        TransferLeg {
            counterpart_transaction_id: Some(incoming.id),
            counterpart_account_id: Some(world.savings.id),
        }
    );
    assert_eq!(
        legs[&incoming.id],
        TransferLeg {
            counterpart_transaction_id: Some(out.id),
            counterpart_account_id: Some(world.checking.id),
        }
    );

    Ok(())
}

#[laravel::test]
async fn transfer_pairer_does_not_pair_legs_that_are_not_a_transfer_between_two_accounts(
    _app: Application,
) -> laravel::Result<()> {
    let world = pairer_world().await?;
    let cases = [
        ("three days apart", "2026-10-08", 50_000, false, "EUR"),
        ("different amount", "2026-10-05", 49_999, false, "EUR"),
        ("same account", "2026-10-05", 50_000, true, "EUR"),
        ("different currency", "2026-10-05", 50_000, false, "USD"),
    ];

    for (case, in_date, in_amount, same_account, in_currency) in cases {
        let out = charge(&world.checking, "2026-10-05", -50_000, "PAGO", None).await?;
        let account = if same_account { &world.checking } else { &world.savings };
        let incoming = charge_in(account, in_date, in_amount, "INGRESO", None, in_currency).await?;

        assert!(pair_legs(&[&out, &incoming]).await?.is_empty(), "{case}");
    }

    Ok(())
}

#[laravel::test]
async fn transfer_pairer_pairs_each_leg_once_with_the_closest_one_in_time(_app: Application) -> laravel::Result<()> {
    let world = pairer_world().await?;
    let out = charge(&world.checking, "2026-10-05", -50_000, "TRASPASO", None).await?;
    let far = charge(&world.savings, "2026-10-07", 50_000, "TRASPASO RECIBIDO", None).await?;
    let near = charge(&world.savings, "2026-10-05", 50_000, "TRASPASO RECIBIDO", None).await?;

    let legs = pair_legs(&[&out, &far, &near]).await?;

    assert_eq!(legs[&out.id].counterpart_transaction_id, Some(near.id));
    assert!(!legs.contains_key(&far.id));

    Ok(())
}

#[laravel::test]
async fn transfer_pairer_takes_a_transfer_saving_or_investment_category_as_one_leg_with_an_unknown_counterpart(
    _app: Application,
) -> laravel::Result<()> {
    let world = pairer_world().await?;

    for kind in [CategoryType::Transfer, CategoryType::Savings, CategoryType::Investment] {
        let category = category_of(&world.user, kind, None, None).await?;
        let leg = charge(&world.checking, "2026-10-05", -20_000, "APORTACION", Some(&category)).await?;
        let spend_category = expense_category(&world.user, None).await?;
        let spend = charge(&world.checking, "2026-10-05", -2000, "CAFE", Some(&spend_category)).await?;

        let legs = pair_legs(&[&leg, &spend]).await?;

        assert!(legs.contains_key(&leg.id), "{kind:?}");
        assert!(!legs.contains_key(&spend.id), "{kind:?}");
        assert!(!legs[&leg.id].is_internal(), "{kind:?}");
    }

    Ok(())
}

#[laravel::test]
async fn transfer_pairer_never_pairs_a_leg_filed_as_an_expense_or_an_income(_app: Application) -> laravel::Result<()> {
    let world = pairer_world().await?;
    let expense = expense_category(&world.user, None).await?;
    let income = income_category(&world.user, None).await?;
    let rent = charge(&world.checking, "2026-10-01", -100_000, "ALQUILER", Some(&expense)).await?;
    let salary = charge(&world.savings, "2026-10-01", 100_000, "NOMINA", Some(&income)).await?;

    assert!(pair_legs(&[&rent, &salary]).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn transfer_pairer_gives_a_credit_card_payment_five_days_to_settle(_app: Application) -> laravel::Result<()> {
    let world = pairer_world().await?;
    let card = create!(Account::factory().credit_card() { user_id: world.user.id, currency_code: "EUR" }).await?;
    let payment = charge(&world.checking, "2026-10-05", -90_000, "PAGO TARJETA", None).await?;
    let settled = charge(&card, "2026-10-09", 90_000, "PAGO RECIBIDO", None).await?;

    let legs = pair_legs(&[&payment, &settled]).await?;

    assert_eq!(legs[&payment.id].counterpart_account_id, Some(card.id));

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// EstimateCalculator
// ---------------------------------------------------------------------------------------------

const ESTIMATE_START: &str = "2026-11-10";

type Estimates = HashMap<String, CategoryEstimate>;

fn estimate_key(account: &Account, category: Option<&Category>, month: &str) -> String {
    format!(
        "{}|{}|{month}",
        account.id,
        category.map_or_else(String::new, |category| category.id.to_string())
    )
}

async fn estimates_of_kind(user: &User, kind: ForecastEstimateKind, horizon_months: i32) -> laravel::Result<Estimates> {
    let plan = plan::build(user, space_of(user), None, horizon_months, day(ESTIMATE_START)).await?;

    Ok(plan
        .category_estimates
        .into_iter()
        .filter(|estimate| estimate.kind == kind)
        .map(|estimate| {
            let key = format!(
                "{}|{}|{}",
                estimate.account_id,
                estimate.category_id.map_or_else(String::new, |id| id.to_string()),
                estimate.month
            );

            (key, estimate)
        })
        .collect())
}

/// The spend estimates of the plan starting on `ESTIMATE_START`.
async fn estimates_for(user: &User) -> laravel::Result<Estimates> {
    estimates_of_kind(user, ForecastEstimateKind::Expense, 4).await
}

async fn income_estimates_for(user: &User) -> laravel::Result<Estimates> {
    estimates_of_kind(user, ForecastEstimateKind::Income, 4).await
}

async fn fitting_budget(user: &User, limit: i64, categories: &[&Category]) -> laravel::Result<Budget> {
    let budget = create!(Budget::factory().monthly() { user_id: user.id, period_start_day: Some(1) }).await?;
    budget
        .categories()
        .sync(categories.iter().map(|category| category.id).collect::<Vec<_>>())
        .await?;
    create!(BudgetPeriod::factory() {
        budget_id: budget.id,
        start_date: day("2026-11-01"),
        end_date: day("2026-11-30"),
        allocated_amount: limit,
    })
    .await?;

    Ok(budget)
}

struct EstimateWorld {
    user: User,
    account: Account,
    food: Category,
    groceries: Category,
    restaurants: Category,
}

impl EstimateWorld {
    fn key(&self, month: &str) -> String {
        estimate_key(&self.account, Some(&self.food), month)
    }

    async fn another_checking(&self) -> laravel::Result<Account> {
        checking(&self.user).await
    }
}

async fn estimate_world() -> laravel::Result<EstimateWorld> {
    let user = user_in_eur().await?;
    let account = checking(&user).await?;
    let food = expense_category(&user, None).await?;
    let groceries = expense_category(&user, Some(&food)).await?;
    let restaurants = expense_category(&user, Some(&food)).await?;

    charge(&account, "2026-08-12", -30_000, "MERCADONA", Some(&groceries)).await?;
    charge(&account, "2026-09-12", -35_000, "MERCADONA", Some(&groceries)).await?;
    charge(&account, "2026-09-20", -15_000, "LA TAGLIATELLA", Some(&restaurants)).await?;
    charge(&account, "2026-10-12", -40_000, "MERCADONA", Some(&groceries)).await?;
    charge(&account, "2026-11-03", -15_000, "MERCADONA", Some(&groceries)).await?;

    Ok(EstimateWorld {
        user,
        account,
        food,
        groceries,
        restaurants,
    })
}

#[laravel::test]
async fn estimate_calculator_estimates_each_parent_category_with_the_median_of_the_last_three_complete_months(
    _app: Application,
) -> laravel::Result<()> {
    let world = estimate_world().await?;

    let estimates = estimates_for(&world.user).await?;

    let december = &estimates[&world.key("2026-12")];
    assert_eq!(december.amount, 40_000);
    assert_eq!(december.basis, ForecastEstimateBasis::Median);
    assert_eq!(estimates[&world.key("2027-02")].amount, 40_000);
    assert_eq!(estimates[&world.key("2026-11")].amount, 25_000);

    Ok(())
}

#[laravel::test]
async fn estimate_calculator_leaves_out_what_paid_a_line_the_forecast_still_projects_was_a_one_off_or_moved_between_the_users_accounts(
    _app: Application,
) -> laravel::Result<()> {
    let world = estimate_world().await?;
    let matched = charge(
        &world.account,
        "2026-10-01",
        -90_000,
        "ALQUILER",
        Some(&world.groceries),
    )
    .await?;
    let yearly = create!(ForecastItem::factory().frequency(ForecastFrequency::Yearly) {
        user_id: world.user.id,
        account_id: world.account.id,
    })
    .await?;
    create!(ForecastMatch::factory() { forecast_item_id: yearly.id, transaction_id: matched.id }).await?;
    let one_off = charge(&world.account, "2026-09-25", -200_000, "BODA", Some(&world.restaurants)).await?;
    create!(ForecastExcludedTransaction::factory() { transaction_id: one_off.id }).await?;
    let card = create!(Account::factory().credit_card() { user_id: world.user.id, currency_code: "EUR" }).await?;
    for on in ["2026-08-02", "2026-09-02", "2026-10-02"] {
        charge(&world.account, on, -60_000, "PAGO TARJETA", None).await?;
        charge(&card, on, 60_000, "PAGO RECIBIDO", None).await?;
    }

    let estimates = estimates_for(&world.user).await?;

    assert_eq!(estimates[&world.key("2026-12")].amount, 40_000);
    assert!(!estimates.contains_key(&estimate_key(&world.account, None, "2026-12")));

    Ok(())
}

#[laravel::test]
async fn estimate_calculator_gathers_uncategorized_spend_and_categories_under_30_a_month_into_other_spending(
    _app: Application,
) -> laravel::Result<()> {
    let world = estimate_world().await?;
    let hobbies = expense_category(&world.user, None).await?;
    for on in ["2026-08-05", "2026-09-05", "2026-10-05"] {
        charge(&world.account, on, -1000, "KIOSKO", Some(&hobbies)).await?;
        charge(&world.account, on, -2000, "BIZUM ENVIADO", None).await?;
    }

    let estimates = estimates_for(&world.user).await?;

    let other = &estimates[&estimate_key(&world.account, None, "2026-12")];
    assert_eq!(other.amount, 3000);
    assert_eq!(other.category_id, None);
    assert!(!estimates.contains_key(&estimate_key(&world.account, Some(&hobbies), "2026-12")));

    Ok(())
}

#[laravel::test]
async fn estimate_calculator_reads_the_30_a_month_in_each_accounts_own_currency(
    _app: Application,
) -> laravel::Result<()> {
    let world = estimate_world().await?;
    let yen = create!(Account::factory() {
        user_id: world.user.id,
        r#type: AccountType::Checking,
        currency_code: "JPY",
    })
    .await?;
    let small = expense_category(&world.user, None).await?;
    let large = expense_category(&world.user, None).await?;
    for on in ["2026-08-05", "2026-09-05", "2026-10-05"] {
        charge(&yen, on, -20, "KONBINI", Some(&small)).await?;
        charge(&yen, on, -5000, "RAMEN", Some(&large)).await?;
    }

    let estimates = estimates_for(&world.user).await?;

    assert_eq!(estimates[&estimate_key(&yen, Some(&large), "2026-12")].amount, 5000);
    assert_eq!(estimates[&estimate_key(&yen, None, "2026-12")].amount, 20);

    Ok(())
}

#[laravel::test]
async fn estimate_calculator_stands_on_a_budget_that_fits_the_parent_less_its_concrete_lines(
    _app: Application,
) -> laravel::Result<()> {
    let world = estimate_world().await?;
    fitting_budget(&world.user, 60_000, &[&world.groceries, &world.restaurants]).await?;
    line(
        &world.user,
        &world.account,
        -20_000,
        "2026-11-20",
        ForecastFrequency::Bimonthly,
        Some(&world.groceries),
    )
    .await?;

    let estimates = estimates_for(&world.user).await?;

    let december = &estimates[&world.key("2026-12")];
    assert_eq!(december.amount, 60_000);
    assert_eq!(december.basis, ForecastEstimateBasis::Budget);
    assert_eq!(estimates[&world.key("2027-01")].amount, 40_000);
    assert_eq!(estimates[&world.key("2026-11")].amount, 25_000);

    Ok(())
}

#[laravel::test]
async fn estimate_calculator_ignores_a_budget_that_follows_labels_or_spans_several_parents(
    _app: Application,
) -> laravel::Result<()> {
    for shape in ["label", "several parents"] {
        let world = estimate_world().await?;
        if shape == "label" {
            let budget = fitting_budget(&world.user, 60_000, &[&world.groceries]).await?;
            let label = create!(Label::factory() { user_id: world.user.id }).await?;
            budget.labels().sync(vec![label.id]).await?;
        } else {
            let other = expense_category(&world.user, None).await?;
            fitting_budget(&world.user, 60_000, &[&world.groceries, &other]).await?;
        }

        let estimates = estimates_for(&world.user).await?;

        let december = &estimates[&world.key("2026-12")];
        assert_eq!(december.amount, 40_000, "{shape}");
        assert_eq!(december.basis, ForecastEstimateBasis::Median, "{shape}");
    }

    Ok(())
}

#[laravel::test]
async fn estimate_calculator_splits_a_budget_over_the_accounts_in_the_users_currency_by_what_each_spent(
    _app: Application,
) -> laravel::Result<()> {
    let world = estimate_world().await?;
    let second = world.another_checking().await?;
    let dollars = create!(Account::factory() {
        user_id: world.user.id,
        r#type: AccountType::Checking,
        currency_code: "USD",
    })
    .await?;
    charge(&second, "2026-09-14", -30_000, "CARREFOUR", Some(&world.groceries)).await?;
    for on in ["2026-08-14", "2026-09-14", "2026-10-14"] {
        charge(&dollars, on, -30_000, "WHOLE FOODS", Some(&world.groceries)).await?;
    }
    fitting_budget(&world.user, 80_000, &[&world.groceries]).await?;

    let estimates = estimates_for(&world.user).await?;

    assert_eq!(estimates[&world.key("2026-12")].amount, 64_000);
    assert_eq!(
        estimates[&estimate_key(&second, Some(&world.food), "2026-12")].amount,
        16_000
    );
    let in_dollars = &estimates[&estimate_key(&dollars, Some(&world.food), "2026-12")];
    assert_eq!(in_dollars.basis, ForecastEstimateBasis::Median);
    assert_eq!(in_dollars.amount, 30_000);

    Ok(())
}

#[laravel::test]
async fn estimate_calculator_takes_the_users_adjustment_for_the_months_it_covers(
    _app: Application,
) -> laravel::Result<()> {
    let world = estimate_world().await?;
    create!(ForecastEstimateAdjustment::factory() {
        user_id: world.user.id,
        account_id: world.account.id,
        category_id: world.groceries.id,
        starts_on: day("2027-01-01"),
        ends_on: day("2027-01-31"),
        amount: 10_000,
    })
    .await?;
    create!(ForecastEstimateAdjustment::factory() {
        user_id: world.user.id,
        account_id: world.account.id,
        category_id: None::<Uuid>,
        starts_on: day("2026-12-01"),
        amount: 0,
    })
    .await?;

    let estimates = estimates_for(&world.user).await?;

    let january = &estimates[&world.key("2027-01")];
    assert_eq!(january.amount, 10_000);
    assert_eq!(january.basis, ForecastEstimateBasis::Adjustment);
    let february = &estimates[&world.key("2027-02")];
    assert_eq!(february.amount, 40_000);
    assert_eq!(february.basis, ForecastEstimateBasis::Median);
    let other = &estimates[&estimate_key(&world.account, None, "2026-12")];
    assert_eq!(other.amount, 0);
    assert_eq!(other.basis, ForecastEstimateBasis::Adjustment);

    Ok(())
}

#[laravel::test]
async fn estimate_calculator_weighs_a_shared_account_by_the_users_share_of_it(
    _app: Application,
) -> laravel::Result<()> {
    let world = estimate_world().await?;
    let shared = create!(Account::factory() {
        user_id: world.user.id,
        r#type: AccountType::Checking,
        currency_code: "EUR",
        ownership_percentage: 50_i8,
    })
    .await?;
    for on in ["2026-08-05", "2026-09-05", "2026-10-05"] {
        charge(&shared, on, -10_000, "LUZ", Some(&world.groceries)).await?;
    }

    let estimates = estimates_for(&world.user).await?;

    assert_eq!(
        estimates[&estimate_key(&shared, Some(&world.food), "2026-12")].amount,
        5000
    );

    Ok(())
}

#[laravel::test]
async fn estimate_calculator_weighs_a_transaction_by_its_own_share_over_its_accounts(
    _app: Application,
) -> laravel::Result<()> {
    let world = estimate_world().await?;
    let shared = create!(Account::factory() {
        user_id: world.user.id,
        r#type: AccountType::Checking,
        currency_code: "EUR",
        ownership_percentage: 50_i8,
    })
    .await?;
    for on in ["2026-08-05", "2026-09-05", "2026-10-05"] {
        let mut row = charge(&shared, on, -40_000, "LUZ", Some(&world.groceries)).await?;
        update!(row {
            ownership_percentage: Decimal::from(25)
        })
        .await?;
    }

    let estimates = estimates_for(&world.user).await?;

    assert_eq!(
        estimates[&estimate_key(&shared, Some(&world.food), "2026-12")].amount,
        10_000
    );

    Ok(())
}

#[laravel::test]
async fn estimate_calculator_reads_a_young_account_from_its_first_month_only(_app: Application) -> laravel::Result<()> {
    let world = estimate_world().await?;
    let young = world.another_checking().await?;
    charge(&young, "2026-10-08", -40_000, "LIDL", Some(&world.groceries)).await?;

    let estimates = estimates_for(&world.user).await?;

    assert_eq!(
        estimates[&estimate_key(&young, Some(&world.food), "2026-12")].amount,
        40_000
    );

    Ok(())
}

#[laravel::test]
async fn estimate_calculator_takes_a_parents_concrete_lines_off_its_budget_on_any_account_the_budget_covers(
    _app: Application,
) -> laravel::Result<()> {
    let world = estimate_world().await?;
    let second = world.another_checking().await?;
    fitting_budget(&world.user, 60_000, &[&world.groceries]).await?;
    line(
        &world.user,
        &second,
        -20_000,
        "2026-11-20",
        ForecastFrequency::Monthly,
        Some(&world.groceries),
    )
    .await?;

    let estimates = estimates_for(&world.user).await?;

    assert_eq!(estimates[&world.key("2026-12")].amount, 40_000);

    Ok(())
}

#[laravel::test]
async fn estimate_calculator_counts_what_paid_a_detected_recurring_line_which_no_longer_projects(
    _app: Application,
) -> laravel::Result<()> {
    let world = estimate_world().await?;
    let detected = create!(ForecastItem::factory().detected().amount(-90_000) {
        user_id: world.user.id,
        account_id: world.account.id,
        category_id: world.groceries.id,
        anchor_date: day("2026-08-01"),
    })
    .await?;
    for on in ["2026-08-01", "2026-09-01", "2026-10-01"] {
        let paid = charge(&world.account, on, -90_000, "ALQUILER", Some(&world.groceries)).await?;
        create!(ForecastMatch::factory() {
            forecast_item_id: detected.id,
            occurrence_date: day(on),
            transaction_id: paid.id,
        })
        .await?;
    }

    let estimates = estimates_for(&world.user).await?;

    assert_eq!(estimates[&world.key("2026-12")].amount, 130_000);

    Ok(())
}

#[laravel::test]
async fn estimate_calculator_estimates_each_income_category_with_its_median_landing_on_its_usual_day(
    _app: Application,
) -> laravel::Result<()> {
    let world = estimate_world().await?;
    let work = income_category(&world.user, None).await?;
    let salary = income_category(&world.user, Some(&work)).await?;
    charge(&world.account, "2026-08-27", 250_000, "NOMINA AGOSTO", Some(&salary)).await?;
    charge(
        &world.account,
        "2026-09-25",
        260_000,
        "TRANSFERENCIA NOMINA",
        Some(&salary),
    )
    .await?;
    charge(&world.account, "2026-10-29", 250_000, "ABONO NOMINA OCT", Some(&salary)).await?;

    let estimates = income_estimates_for(&world.user).await?;

    let december = &estimates[&estimate_key(&world.account, Some(&work), "2026-12")];
    assert_eq!(december.amount, 250_000);
    assert_eq!(december.basis, ForecastEstimateBasis::Median);
    assert_eq!(december.day, Some(27));
    assert_eq!(december.profile, None);
    assert_eq!(december.signed_amount(), 250_000);
    let november = &estimates[&estimate_key(&world.account, Some(&work), "2026-11")];
    assert_eq!(november.amount, 250_000);
    assert_eq!(november.spent, 0);
    assert!(
        !estimates_for(&world.user)
            .await?
            .contains_key(&estimate_key(&world.account, Some(&work), "2026-12"))
    );

    Ok(())
}

#[laravel::test]
async fn estimate_calculator_does_not_add_again_the_income_the_start_month_already_received(
    _app: Application,
) -> laravel::Result<()> {
    let world = estimate_world().await?;
    let salary = income_category(&world.user, None).await?;
    for on in ["2026-08-05", "2026-09-05", "2026-10-05"] {
        charge(&world.account, on, 200_000, "NOMINA", Some(&salary)).await?;
    }
    charge(&world.account, "2026-11-05", 180_000, "NOMINA", Some(&salary)).await?;

    let estimates = income_estimates_for(&world.user).await?;

    let november = &estimates[&estimate_key(&world.account, Some(&salary), "2026-11")];
    assert_eq!(november.amount, 20_000);
    assert_eq!(november.planned, Some(200_000));
    assert_eq!(november.spent, 180_000);

    Ok(())
}

#[laravel::test]
async fn estimate_calculator_keeps_other_income_apart_from_other_spending(_app: Application) -> laravel::Result<()> {
    let world = estimate_world().await?;
    let tips = income_category(&world.user, None).await?;
    for on in ["2026-08-05", "2026-09-05", "2026-10-05"] {
        charge(&world.account, on, 1000, "PROPINAS", Some(&tips)).await?;
        charge(&world.account, on, 1500, "BIZUM RECIBIDO", None).await?;
        charge(&world.account, on, -4000, "BIZUM ENVIADO", None).await?;
    }

    let income = income_estimates_for(&world.user).await?;
    let spend = estimates_for(&world.user).await?;

    let other_income = &income[&estimate_key(&world.account, None, "2026-12")];
    assert_eq!(other_income.amount, 2500);
    assert_eq!(other_income.category_id, None);
    assert!(!income.contains_key(&estimate_key(&world.account, Some(&tips), "2026-12")));
    assert_eq!(spend[&estimate_key(&world.account, None, "2026-12")].amount, 4000);

    Ok(())
}

#[laravel::test]
async fn estimate_calculator_takes_an_adjustment_without_a_category_on_the_side_it_was_made_on(
    _app: Application,
) -> laravel::Result<()> {
    let world = estimate_world().await?;
    create!(ForecastEstimateAdjustment::factory() {
        user_id: world.user.id,
        account_id: world.account.id,
        category_id: None::<Uuid>,
        kind: ForecastEstimateKind::Income,
        starts_on: day("2027-01-01"),
        amount: 50_000,
    })
    .await?;

    let income = income_estimates_for(&world.user).await?;

    let january = &income[&estimate_key(&world.account, None, "2027-01")];
    assert_eq!(january.amount, 50_000);
    assert_eq!(january.basis, ForecastEstimateBasis::Adjustment);
    assert!(
        !estimates_for(&world.user)
            .await?
            .contains_key(&estimate_key(&world.account, None, "2027-01"))
    );

    Ok(())
}

#[laravel::test]
async fn estimate_calculator_takes_the_users_adjustment_of_an_income_category_as_income(
    _app: Application,
) -> laravel::Result<()> {
    let world = estimate_world().await?;
    let salary = income_category(&world.user, None).await?;
    for on in ["2026-08-27", "2026-09-27", "2026-10-27"] {
        charge(&world.account, on, 200_000, "NOMINA", Some(&salary)).await?;
    }
    create!(ForecastEstimateAdjustment::factory() {
        user_id: world.user.id,
        account_id: world.account.id,
        category_id: salary.id,
        kind: ForecastEstimateKind::Income,
        starts_on: day("2027-01-01"),
        amount: 230_000,
    })
    .await?;

    let estimates = income_estimates_for(&world.user).await?;

    let january = &estimates[&estimate_key(&world.account, Some(&salary), "2027-01")];
    assert_eq!(january.amount, 230_000);
    assert_eq!(january.basis, ForecastEstimateBasis::Adjustment);
    assert_eq!(january.day, Some(27));
    assert_eq!(
        estimates[&estimate_key(&world.account, Some(&salary), "2026-12")].amount,
        200_000
    );

    Ok(())
}

#[laravel::test]
async fn estimate_calculator_spreads_a_spend_category_by_the_days_it_was_spent_on(
    _app: Application,
) -> laravel::Result<()> {
    let world = estimate_world().await?;

    let estimates = estimates_for(&world.user).await?;
    let profile = estimates[&world.key("2026-12")].profile.clone().expect("a profile");

    // 30,000 + 35,000 + 40,000 on the 12th and 15,000 on the 20th.
    assert_eq!(profile.len(), 31);
    assert_eq!(profile.iter().sum::<i64>(), 10_000);
    assert_eq!(profile[11], 8750);
    assert_eq!(profile[19], 1250);

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// TransferEstimator
// ---------------------------------------------------------------------------------------------

const TRANSFER_START: &str = "2026-11-10";

async fn transfer_plan(user: &User, account_ids: Option<&[Uuid]>) -> laravel::Result<ForecastPlan> {
    plan::build(user, space_of(user), account_ids, 4, day(TRANSFER_START)).await
}

/// The plan's transfer estimates, by "from|to|month".
fn transfer_estimates(plan: &ForecastPlan) -> HashMap<String, &TransferEstimate> {
    plan.transfer_estimates
        .iter()
        .map(|estimate| {
            (
                format!(
                    "{}|{}|{}",
                    estimate.from_account_id, estimate.to_account_id, estimate.month
                ),
                estimate,
            )
        })
        .collect()
}

fn transfer_key(from: &Account, to: &Account, month: &str) -> String {
    format!("{}|{}|{month}", from.id, to.id)
}

/// Each account's projected months, by account id.
fn projected_months(input: &ProjectionInput) -> HashMap<String, Vec<ProjectedMonth>> {
    projector::project(input)
        .accounts
        .into_iter()
        .map(|account| (account.account_id, account.months))
        .collect()
}

fn without_transfer_estimates(input: &ProjectionInput) -> ProjectionInput {
    ProjectionInput {
        occurrences: input
            .occurrences
            .iter()
            .filter(|occurrence| !occurrence.item_id.starts_with("transfer-estimate:"))
            .cloned()
            .collect(),
        ..input.clone()
    }
}

fn closes(months: &[ProjectedMonth]) -> Vec<i64> {
    months.iter().map(|month| month.close).collect()
}

fn account_ids_of(plan: &ForecastPlan) -> Vec<String> {
    plan.input.accounts.iter().map(|account| account.id.clone()).collect()
}

async fn move_between(from: &Account, to: &Account, on: &str, amount: i64) -> laravel::Result<()> {
    charge(from, on, -amount, &format!("TRASPASO A {}", to.name), None).await?;
    charge(to, on, amount, &format!("TRASPASO DE {}", from.name), None).await?;

    Ok(())
}

struct PayrollWorld {
    user: User,
    payroll: Account,
    daily: Account,
}

/// Salary in Payroll, part of it moved to Daily, where the card is spent.
async fn payroll_world() -> laravel::Result<PayrollWorld> {
    let user = user_in_eur().await?;
    let payroll = account_of(&user, AccountType::Checking, "Payroll").await?;
    let daily = account_of(&user, AccountType::Checking, "Daily").await?;
    balance_on(&payroll, "2026-11-09", 300_000).await?;
    balance_on(&daily, "2026-11-09", 300_000).await?;
    let salary = named_income_category(&user, "Salary").await?;
    let groceries = named_expense_category(&user, "Groceries").await?;
    let leisure = named_expense_category(&user, "Leisure").await?;

    for on in ["2026-07-28", "2026-08-27", "2026-09-26", "2026-10-27"] {
        charge(&payroll, on, 250_000, "NOMINA", Some(&salary)).await?;
    }
    for (on, amount) in [
        ("2026-08-01", 150_000),
        ("2026-09-02", 148_000),
        ("2026-10-01", 152_000),
        ("2026-11-01", 150_000),
    ] {
        move_between(&payroll, &daily, on, amount).await?;
    }
    for month in ["2026-08", "2026-09", "2026-10"] {
        for (day_of_month, amount) in [(4, -30_000), (11, -35_000), (18, -25_000), (25, -30_000)] {
            charge(
                &daily,
                &format!("{month}-{day_of_month:02}"),
                amount,
                "MERCADONA",
                Some(&groceries),
            )
            .await?;
        }
        charge(&daily, &format!("{month}-15"), -20_000, "CINE", Some(&leisure)).await?;
    }
    charge(&daily, "2026-11-04", -30_000, "MERCADONA", Some(&groceries)).await?;

    Ok(PayrollWorld { user, payroll, daily })
}

#[laravel::test]
async fn transfer_estimator_projects_the_transfer_every_month_at_its_median_on_its_usual_day(
    _app: Application,
) -> laravel::Result<()> {
    let world = payroll_world().await?;

    let plan = transfer_plan(&world.user, None).await?;
    let estimates = transfer_estimates(&plan);
    let key = |month: &str| transfer_key(&world.payroll, &world.daily, month);

    assert_eq!(estimates.len(), 4);
    assert_eq!(estimates[&key("2026-12")].amount, 150_000);
    assert_eq!(estimates[&key("2026-12")].date, day("2026-12-01"));
    assert_eq!(estimates[&key("2027-02")].amount, 150_000);
    assert_eq!(estimates[&key("2027-02")].date, day("2027-02-01"));
    let november = estimates[&key("2026-11")];
    assert_eq!(
        (november.amount, november.moved, november.planned),
        (0, 150_000, 150_000)
    );
    assert_eq!(november.to_occurrence(), None);

    Ok(())
}

#[laravel::test]
async fn transfer_estimator_keeps_the_transfer_out_of_both_accounts_category_medians(
    _app: Application,
) -> laravel::Result<()> {
    let world = payroll_world().await?;

    let plan = transfer_plan(&world.user, None).await?;
    let december: Vec<&CategoryEstimate> = plan
        .category_estimates
        .iter()
        .filter(|estimate| estimate.month == "2026-12")
        .collect();

    assert!(december.iter().all(|estimate| estimate.category_id.is_some()));
    assert_eq!(
        december.iter().map(|estimate| estimate.signed_amount()).sum::<i64>(),
        250_000 - 140_000
    );

    Ok(())
}

#[laravel::test]
async fn transfer_estimator_keeps_each_account_roughly_flat_the_total_unchanged_and_daily_without_an_alert(
    _app: Application,
) -> laravel::Result<()> {
    let world = payroll_world().await?;
    let input = transfer_plan(&world.user, None).await?.input;
    let before_input = without_transfer_estimates(&input);

    let after = projected_months(&input);
    let before = projected_months(&before_input);
    let total = |input: &ProjectionInput| closes(&projector::project(input).total);
    let level = |months: &[ProjectedMonth]| alerts::evaluate(months, Some(0)).level;
    let (daily, payroll) = (world.daily.id.to_string(), world.payroll.id.to_string());

    assert_eq!(closes(&before[&daily]), [190_000, 50_000, -90_000, -230_000]);
    assert_eq!(closes(&before[&payroll]), [550_000, 800_000, 1_050_000, 1_300_000]);
    assert_eq!(closes(&after[&daily]), [190_000, 200_000, 210_000, 220_000]);
    assert_eq!(closes(&after[&payroll]), [550_000, 650_000, 750_000, 850_000]);
    assert_eq!(total(&input), total(&before_input));
    assert_eq!(level(&before[&daily]), Some(ForecastAlertLevel::Strong));
    assert_eq!(level(&after[&daily]), None);

    Ok(())
}

#[laravel::test]
async fn transfer_estimator_moves_a_contribution_into_an_investment_account_which_only_the_projection_covers(
    _app: Application,
) -> laravel::Result<()> {
    let user = user_in_eur().await?;
    let checking = account_of(&user, AccountType::Checking, "Checking").await?;
    let fund = account_of(&user, AccountType::Investment, "Index fund").await?;
    balance_on(&checking, "2026-11-09", 500_000).await?;
    balance_on(&fund, "2026-11-09", 1_000_000).await?;
    for on in ["2026-08-15", "2026-09-15", "2026-10-15"] {
        move_between(&checking, &fund, on, 30_000).await?;
    }

    let plan = transfer_plan(&user, None).await?;
    let months = projected_months(&plan.input);

    let november = transfer_estimates(&plan)[&transfer_key(&checking, &fund, "2026-11")];
    assert_eq!(november.amount, 30_000);
    assert_eq!(november.date, day("2026-11-15"));
    assert!(plan.category_estimates.is_empty());
    assert_eq!(
        closes(&months[&checking.id.to_string()]),
        [470_000, 440_000, 410_000, 380_000]
    );
    assert_eq!(
        closes(&months[&fund.id.to_string()]),
        [1_030_000, 1_060_000, 1_090_000, 1_120_000]
    );

    Ok(())
}

#[laravel::test]
async fn transfer_estimator_counts_a_transfer_to_a_loan_the_forecast_leaves_out_as_money_leaving_once(
    _app: Application,
) -> laravel::Result<()> {
    let user = user_in_eur().await?;
    let checking = account_of(&user, AccountType::Checking, "Checking").await?;
    let loan = create!(Account::factory().loan() { user_id: user.id, name: "Car loan", currency_code: "EUR" }).await?;
    balance_on(&checking, "2026-11-09", 500_000).await?;
    for on in ["2026-08-05", "2026-09-05", "2026-10-05", "2026-11-05"] {
        move_between(&checking, &loan, on, 40_000).await?;
    }

    let plan = transfer_plan(&user, None).await?;
    let projection = projector::project(&plan.input);

    assert_eq!(account_ids_of(&plan), [checking.id.to_string()]);
    let december = transfer_estimates(&plan)[&transfer_key(&checking, &loan, "2026-12")];
    assert_eq!(december.amount, 40_000);
    assert_eq!(december.date, day("2026-12-05"));
    assert!(plan.category_estimates.is_empty());
    assert_eq!(
        closes(&projection.accounts[0].months),
        [500_000, 460_000, 420_000, 380_000]
    );
    assert_eq!(closes(&projection.total), [500_000, 460_000, 420_000, 380_000]);
    // `ForecastPlanRows` is not ported yet: its "Checking -> Car loan" row is read from the names.
    assert_eq!(plan.occurrence_names()[&december.key()], "Checking → Car loan");

    Ok(())
}

#[laravel::test]
async fn transfer_estimator_counts_paying_off_a_card_the_forecast_leaves_out_as_money_leaving_checking_and_leaves_the_cards_own_spending_out(
    _app: Application,
) -> laravel::Result<()> {
    let user = user_in_eur().await?;
    let checking = account_of(&user, AccountType::Checking, "Checking").await?;
    let card = account_of(&user, AccountType::CreditCard, "Visa").await?;
    balance_on(&checking, "2026-11-09", 500_000).await?;
    let groceries = named_expense_category(&user, "Groceries").await?;
    for month in ["2026-08", "2026-09", "2026-10", "2026-11"] {
        charge(&checking, &format!("{month}-03"), -60_000, "LIQUIDACION TARJETA", None).await?;
        charge(&card, &format!("{month}-06"), 60_000, "PAGO TARJETA", None).await?;
        charge(&card, &format!("{month}-08"), -60_000, "MERCADONA", Some(&groceries)).await?;
    }

    let plan = transfer_plan(&user, None).await?;
    let projection = projector::project(&plan.input);

    assert_eq!(account_ids_of(&plan), [checking.id.to_string()]);
    let december = transfer_estimates(&plan)[&transfer_key(&checking, &card, "2026-12")];
    assert_eq!(december.amount, 60_000);
    assert_eq!(december.date, day("2026-12-03"));
    assert!(plan.category_estimates.is_empty());
    assert_eq!(
        closes(&projection.accounts[0].months),
        [500_000, 440_000, 380_000, 320_000]
    );

    Ok(())
}

#[laravel::test]
async fn transfer_estimator_keeps_paying_off_a_card_whose_payment_never_pairs_as_an_expense_of_checking(
    _app: Application,
) -> laravel::Result<()> {
    let user = user_in_eur().await?;
    let checking = account_of(&user, AccountType::Checking, "Checking").await?;
    let card = account_of(&user, AccountType::CreditCard, "Visa").await?;
    balance_on(&checking, "2026-11-09", 500_000).await?;
    let groceries = named_expense_category(&user, "Groceries").await?;
    for month in ["2026-08", "2026-09", "2026-10", "2026-11"] {
        charge(&checking, &format!("{month}-03"), -60_000, "LIQUIDACION TARJETA", None).await?;
        charge(&card, &format!("{month}-08"), -60_000, "MERCADONA", Some(&groceries)).await?;
    }

    let plan = transfer_plan(&user, None).await?;

    assert_eq!(account_ids_of(&plan), [checking.id.to_string()]);
    assert!(plan.transfer_estimates.is_empty());
    assert!(
        plan.category_estimates
            .iter()
            .all(|estimate| estimate.account_id != card.id)
    );
    let december_spend: i64 = plan
        .category_estimates
        .iter()
        .filter(|estimate| estimate.account_id == checking.id && estimate.month == "2026-12")
        .map(|estimate| estimate.amount)
        .sum();
    assert_eq!(december_spend, 60_000);

    Ok(())
}

#[laravel::test]
async fn transfer_estimator_nets_what_comes_back_against_what_goes_and_goes_the_way_the_median_says(
    _app: Application,
) -> laravel::Result<()> {
    let user = user_in_eur().await?;
    let checking = checking(&user).await?;
    let savings = savings(&user).await?;
    for month in ["2026-08", "2026-09", "2026-10"] {
        move_between(&savings, &checking, &format!("{month}-03"), 50_000).await?;
        move_between(&checking, &savings, &format!("{month}-20"), 10_000).await?;
    }

    let plan = transfer_plan(&user, None).await?;
    let estimates = transfer_estimates(&plan);

    let december = estimates
        .get(&transfer_key(&savings, &checking, "2026-12"))
        .expect("the savings to checking transfer");
    assert_eq!(december.amount, 40_000);
    assert_eq!(december.date, day("2026-12-03"));
    assert!(
        estimates
            .values()
            .all(|estimate| estimate.from_account_id == savings.id)
    );

    Ok(())
}

#[laravel::test]
async fn transfer_estimator_projects_nothing_for_a_pair_whose_median_is_zero_or_a_leg_whose_other_side_is_not_in_the_app(
    _app: Application,
) -> laravel::Result<()> {
    let user = user_in_eur().await?;
    let checking = checking(&user).await?;
    let savings = savings(&user).await?;
    charge(&savings, "2026-07-31", 500, "INTERESES", None).await?;
    move_between(&checking, &savings, "2026-09-10", 200_000).await?;
    for on in ["2026-08-01", "2026-09-01", "2026-10-01"] {
        let transfer = category_of(&user, CategoryType::Transfer, None, None).await?;
        charge(&checking, on, -25_000, "TRASPASO A OTRO BANCO", Some(&transfer)).await?;
    }

    assert!(transfer_plan(&user, None).await?.transfer_estimates.is_empty());

    Ok(())
}

#[laravel::test]
async fn transfer_estimator_lets_a_manual_transfer_line_project_on_its_own_leaving_what_paid_it_out_of_the_median(
    _app: Application,
) -> laravel::Result<()> {
    let user = user_in_eur().await?;
    let checking = checking(&user).await?;
    let savings = savings(&user).await?;
    let manual = create!(ForecastItem::factory().transfer(Some(&savings)).amount(-20_000) {
        user_id: user.id,
        account_id: checking.id,
        anchor_date: day("2026-08-02"),
    })
    .await?;
    for on in ["2026-08-02", "2026-09-02", "2026-10-02"] {
        let out = charge(&checking, on, -20_000, "AHORRO", None).await?;
        let incoming = charge(&savings, on, 20_000, "AHORRO", None).await?;
        for paid in [&out, &incoming] {
            create!(ForecastMatch::factory() {
                forecast_item_id: manual.id,
                transaction_id: paid.id,
                occurrence_date: day(on),
            })
            .await?;
        }
    }

    let plan = transfer_plan(&user, None).await?;

    let mut item_ids: Vec<&str> = plan
        .input
        .occurrences
        .iter()
        .map(|occurrence| occurrence.item_id.as_str())
        .collect();
    item_ids.dedup();
    assert!(plan.transfer_estimates.is_empty());
    assert_eq!(item_ids, [manual.id.to_string()]);

    Ok(())
}

#[laravel::test]
async fn transfer_estimator_shows_the_usual_transfer_in_the_plan_of_both_accounts(
    _app: Application,
) -> laravel::Result<()> {
    let user = user_in_eur().await?;
    let payroll = account_of(&user, AccountType::Checking, "Payroll").await?;
    let daily = account_of(&user, AccountType::Checking, "Daily").await?;
    for on in ["2026-08-01", "2026-09-01", "2026-10-01", "2026-11-01"] {
        move_between(&payroll, &daily, on, 150_000).await?;
    }

    // `ForecastPlanRows` is not ported yet, so what its rows are built from is checked: the usual
    // transfer reaches the plan of either account, named "Payroll → Daily".
    for selected in [daily.id, payroll.id] {
        let plan = transfer_plan(&user, Some(&[selected])).await?;

        assert_eq!(plan.transfer_estimates.len(), 4);
        let december = transfer_estimates(&plan)[&transfer_key(&payroll, &daily, "2026-12")];
        assert_eq!(december.amount, 150_000);
        assert_eq!(december.date, day("2026-12-01"));
        assert_eq!(plan.occurrence_names()[&december.key()], "Payroll → Daily");
    }
    let november = &transfer_plan(&user, None).await?.transfer_estimates[0];
    assert_eq!(
        (november.month.as_str(), november.planned, november.moved),
        ("2026-11", 150_000, 150_000)
    );

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// ForecastPlanBuilder
// ---------------------------------------------------------------------------------------------

struct PlanWorld {
    user: User,
    checking: Account,
    savings: Account,
    rent: ForecastItem,
    saving: ForecastItem,
}

async fn plan_world() -> laravel::Result<PlanWorld> {
    let user = user_in_eur().await?;
    let checking = account_of(&user, AccountType::Checking, "A checking").await?;
    let savings = account_of(&user, AccountType::Savings, "B savings").await?;
    balance_on(&checking, "2026-11-01", 150_000).await?;
    balance_on(&savings, "2026-10-15", 900_000).await?;
    create!(ForecastAccountSetting::factory() {
        account_id: savings.id,
        annual_rate_bps: 250_i32,
        minimum_balance: 500_000_i64,
    })
    .await?;
    let rent = line(
        &user,
        &checking,
        -80_000,
        "2026-01-01",
        ForecastFrequency::Monthly,
        None,
    )
    .await?;
    let saving = create!(ForecastItem::factory().transfer(Some(&savings)).amount(-20_000) {
        user_id: user.id,
        account_id: checking.id,
        frequency: ForecastFrequency::Monthly,
        anchor_date: day("2026-01-05"),
    })
    .await?;

    Ok(PlanWorld {
        user,
        checking,
        savings,
        rent,
        saving,
    })
}

async fn build_plan(
    world: &PlanWorld,
    account_ids: Option<&[Uuid]>,
    horizon_months: i32,
) -> laravel::Result<ForecastPlan> {
    plan::build(
        &world.user,
        space_of(&world.user),
        account_ids,
        horizon_months,
        day("2026-11-10"),
    )
    .await
}

fn occurrence_item_ids(plan: &ForecastPlan) -> Vec<String> {
    let mut ids: Vec<String> = Vec::new();
    for occurrence in &plan.input.occurrences {
        if !ids.contains(&occurrence.item_id) {
            ids.push(occurrence.item_id.clone());
        }
    }

    ids
}

fn sorted(mut ids: Vec<String>) -> Vec<String> {
    ids.sort();

    ids
}

#[laravel::test]
async fn forecast_plan_builder_gathers_the_accounts_their_lines_and_their_estimates_into_the_projectors_input(
    _app: Application,
) -> laravel::Result<()> {
    let world = plan_world().await?;
    let food = expense_category(&world.user, None).await?;
    for on in ["2026-08-12", "2026-09-12", "2026-10-12"] {
        charge(&world.checking, on, -30_000, "MERCADONA", Some(&food)).await?;
    }

    let plan = build_plan(&world, None, 3).await?;
    let input = &plan.input;

    assert_eq!(input.start_date, day("2026-11-10"));
    assert_eq!(input.horizon_months, 3);
    assert_eq!(input.accounts.len(), 2);
    assert_eq!(
        (input.accounts[0].id.as_str(), input.accounts[0].opening_balance),
        (world.checking.id.to_string().as_str(), 150_000)
    );
    assert_eq!(input.accounts[0].annual_rate_bps, None);
    assert_eq!(input.accounts[0].minimum_balance, None);
    assert_eq!(
        (input.accounts[1].id.as_str(), input.accounts[1].opening_balance),
        (world.savings.id.to_string().as_str(), 900_000)
    );
    assert_eq!(input.accounts[1].annual_rate_bps, Some(250));
    assert_eq!(input.accounts[1].minimum_balance, Some(500_000));
    assert_eq!(
        input
            .occurrences
            .iter()
            .map(|occurrence| format!("{}@{}", occurrence.item_id, occurrence.date))
            .collect::<Vec<_>>(),
        [
            format!("{}@2026-12-01", world.rent.id),
            format!("{}@2026-12-05", world.saving.id),
            format!("{}@2027-01-01", world.rent.id),
            format!("{}@2027-01-05", world.saving.id),
        ]
    );
    assert_eq!(
        input
            .estimates
            .iter()
            .map(|estimate| (estimate.account_id.clone(), estimate.month.clone(), estimate.amount))
            .collect::<Vec<_>>(),
        ["2026-11", "2026-12", "2027-01"]
            .map(|month| (world.checking.id.to_string(), month.to_owned(), 30_000))
            .to_vec()
    );
    assert_eq!(plan.category_estimates.len(), 3);
    assert_eq!(projector::project(input).accounts.len(), 2);

    Ok(())
}

#[laravel::test]
async fn forecast_plan_builder_projects_the_lines_the_user_made_by_hand_not_the_detected_recurring_ones(
    _app: Application,
) -> laravel::Result<()> {
    let world = plan_world().await?;
    let detected = create!(ForecastItem::factory().detected().amount(-5000) {
        user_id: world.user.id,
        account_id: world.checking.id,
        frequency: ForecastFrequency::Monthly,
        anchor_date: day("2026-01-10"),
    })
    .await?;

    let plan = build_plan(&world, None, 3).await?;

    assert_eq!(
        occurrence_item_ids(&plan),
        [world.rent.id.to_string(), world.saving.id.to_string()]
    );
    assert!(plan.items.iter().all(|line| line.item.id != detected.id));
    assert!(ForecastItem::find(detected.id).await?.is_some());

    Ok(())
}

#[laravel::test]
async fn forecast_plan_builder_narrows_to_the_selected_accounts_and_keeps_the_transfers_that_reach_them(
    _app: Application,
) -> laravel::Result<()> {
    let world = plan_world().await?;

    let plan = build_plan(&world, Some(&[world.savings.id]), 3).await?;

    assert_eq!(account_ids_of(&plan), [world.savings.id.to_string()]);
    assert_eq!(occurrence_item_ids(&plan), [world.saving.id.to_string()]);

    Ok(())
}

#[laravel::test]
async fn forecast_plan_builder_leaves_out_the_accounts_the_user_excluded_archived_lines_and_other_users_lines_but_keeps_the_transfers_leaving_to_an_excluded_account(
    _app: Application,
) -> laravel::Result<()> {
    let world = plan_world().await?;
    exclude(&world.savings).await?;
    create!(ForecastItem::factory().archived().amount(-5000) {
        user_id: world.user.id,
        account_id: world.checking.id,
        anchor_date: day("2026-01-15"),
    })
    .await?;
    let partner = User::factory().create().await?;
    let partner_account = create!(Account::factory() {
        r#type: AccountType::Checking,
        user_id: partner.id,
        space_id: space_of(&world.user),
    })
    .await?;
    create!(ForecastItem::factory().amount(-5000) {
        user_id: partner.id,
        account_id: partner_account.id,
        anchor_date: day("2026-01-15"),
    })
    .await?;

    let plan = build_plan(&world, None, 2).await?;

    assert_eq!(account_ids_of(&plan), [world.checking.id.to_string()]);
    assert_eq!(
        sorted(occurrence_item_ids(&plan)),
        sorted(vec![world.rent.id.to_string(), world.saving.id.to_string()])
    );

    Ok(())
}

async fn exclude(account: &Account) -> laravel::Result<()> {
    let mut setting = ForecastAccountSetting::query()
        .filter(ForecastAccountSetting::account_id.eq(account.id))
        .first()
        .await?
        .expect("the account's setting");
    laravel::model::update!(setting { included: false }).await?;

    Ok(())
}

#[laravel::test]
async fn forecast_plan_builder_keeps_a_transfer_from_an_excluded_account_into_an_included_one(
    _app: Application,
) -> laravel::Result<()> {
    let world = plan_world().await?;
    exclude(&world.savings).await?;
    let back = create!(ForecastItem::factory().transfer(Some(&world.checking)).amount(-10_000) {
        user_id: world.user.id,
        account_id: world.savings.id,
        anchor_date: day("2026-01-20"),
    })
    .await?;

    let plan = build_plan(&world, None, 2).await?;

    assert!(occurrence_item_ids(&plan).contains(&back.id.to_string()));

    Ok(())
}

#[laravel::test]
async fn forecast_plan_builder_runs_nothing_on_its_own_so_a_user_without_the_forecast_flag_sees_no_change(
    _app: Application,
) -> laravel::Result<()> {
    let world = plan_world().await?;
    assert!(!world.user.features().active(app::features::forecast).await?);
    let queue = laravel::queue::fake();

    for month in 5..=10 {
        charge(
            &world.checking,
            &format!("2026-{month:02}-03"),
            -6000,
            "RECIBO IBERDROLA",
            None,
        )
        .await?;
    }

    queue.assert_nothing_pushed();
    assert_eq!(ForecastItem::query().count().await?, 2);
    assert_eq!(ForecastMatch::query().count().await?, 0);
    assert_eq!(ForecastExcludedTransaction::query().count().await?, 0);

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// ForecastAccounts: by type and by position
// ---------------------------------------------------------------------------------------------

#[laravel::test]
async fn forecast_accounts_decide_by_type_which_accounts_are_in_and_which_are_projection_only(
    _app: Application,
) -> laravel::Result<()> {
    let cases = [
        ("checking", AccountType::Checking, true, false),
        ("savings", AccountType::Savings, true, false),
        ("credit card", AccountType::CreditCard, false, false),
        ("investment", AccountType::Investment, true, true),
        ("retirement", AccountType::Retirement, true, true),
        ("others", AccountType::Others, true, true),
        ("loan", AccountType::Loan, false, true),
        ("real estate", AccountType::RealEstate, false, true),
    ];

    for (case, kind, included, projection_only) in cases {
        let user = user_in_eur().await?;
        let space_id = space_of(&user);
        let account = account_of(&user, kind, "Account").await?;
        balance_on(&account, "2026-11-20", 100_000).await?;

        let settings = plan::settings(user.id, space_id).await?;
        let covered: Vec<Uuid> = plan::included(user.id, space_id, &settings)
            .await?
            .iter()
            .map(|account| account.id)
            .collect();
        let choices = plan::choices(user.id, space_id).await?;

        assert_eq!(covered, if included { vec![account.id] } else { vec![] }, "{case}");
        assert_eq!(choices.len(), 1, "{case}");
        assert_eq!(choices[0].id, account.id, "{case}");
        assert_eq!(choices[0].included, included, "{case}");
        assert_eq!(choices[0].projection_only, projection_only, "{case}");
    }

    Ok(())
}

#[laravel::test]
async fn forecast_accounts_keep_what_the_user_saved_over_what_the_type_says(_app: Application) -> laravel::Result<()> {
    let user = user_in_eur().await?;
    let loan = account_of(&user, AccountType::Loan, "Mortgage").await?;
    let checking = account_of(&user, AccountType::Checking, "Checking").await?;
    balance_on(&loan, "2026-11-20", -15_000_000).await?;
    balance_on(&checking, "2026-11-20", 100_000).await?;
    create!(ForecastAccountSetting::factory() { account_id: loan.id, included: true }).await?;
    create!(ForecastAccountSetting::factory() { account_id: checking.id, included: false }).await?;

    let settings = plan::settings(user.id, space_of(&user)).await?;
    let covered: Vec<Uuid> = plan::included(user.id, space_of(&user), &settings)
        .await?
        .iter()
        .map(|account| account.id)
        .collect();

    assert_eq!(covered, [loan.id]);

    Ok(())
}

#[laravel::test]
async fn forecast_accounts_include_and_offer_the_accounts_by_position_then_by_name(
    _app: Application,
) -> laravel::Result<()> {
    let user = user_in_eur().await?;
    let space_id = space_of(&user);
    let mut expected = Vec::new();
    for (name, position, kind) in [
        ("Zeta", 0_u32, AccountType::Checking),
        ("Brokerage", 1, AccountType::Investment),
        ("Alpha", 2, AccountType::Checking),
        ("Beta", 2, AccountType::Checking),
    ] {
        let account = create!(Account::factory() {
            user_id: user.id,
            name: name,
            r#type: kind,
            currency_code: "EUR",
            position,
        })
        .await?;
        balance_on(&account, "2026-11-20", 100_000).await?;
        expected.push(account.id);
    }

    let settings = plan::settings(user.id, space_id).await?;
    let covered: Vec<Uuid> = plan::included(user.id, space_id, &settings)
        .await?
        .iter()
        .map(|account| account.id)
        .collect();
    let offered: Vec<Uuid> = plan::choices(user.id, space_id)
        .await?
        .iter()
        .map(|choice| choice.id)
        .collect();

    assert_eq!(covered, expected);
    assert_eq!(offered, expected);

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// ForecastSalaryScenarioTest
// ---------------------------------------------------------------------------------------------

struct SalaryScenario {
    user: User,
    account: Account,
    salary: Category,
    groceries: Category,
    plan: ForecastPlan,
}

/// The account the first version of the forecast got wrong: a salary whose description and payer
/// change from one payment to the next, paid between the 22nd and the 29th; an extra payment one
/// July in another category; and groceries spread over the month.
async fn salary_scenario(app: &Application) -> laravel::Result<SalaryScenario> {
    app.travel_to("2026-10-10T12:00:00Z".parse::<Timestamp>()?);
    let user = user_in_eur().await?;
    let account = checking(&user).await?;
    balance_on(&account, "2026-10-09", 120_000).await?;
    let salary = named_income_category(&user, "Salary").await?;
    let bonus = named_income_category(&user, "Phantom Shares").await?;
    let groceries = named_expense_category(&user, "Groceries").await?;

    for (on, amount, description, payer, category) in [
        ("2026-04-24", 284_000, "NOMINA ABRIL ACME SL", Some("ACME SL"), &salary),
        (
            "2026-05-28",
            286_500,
            "TRANSF. ACME SPAIN S.L. SALARIO",
            Some("ACME SPAIN S.L."),
            &salary,
        ),
        ("2026-06-26", 285_000, "ABONO NOMINA 06/26", None, &salary),
        ("2026-07-29", 290_000, "NOMINA JULIO", Some("ACME SPAIN SL"), &salary),
        (
            "2026-08-27",
            287_000,
            "TRANSFERENCIA DE ACME SL CONCEPTO NOMINA 08",
            Some("ACME"),
            &salary,
        ),
        (
            "2026-09-22",
            286_000,
            "ABONO NÓMINA SEPTIEMBRE",
            Some("Acme Spain, S.L."),
            &salary,
        ),
        (
            "2026-07-15",
            600_000,
            "PHANTOM SHARES PAYOUT",
            Some("ACME HOLDING"),
            &bonus,
        ),
    ] {
        let mut payment = charge(&account, on, amount, description, Some(category)).await?;
        update!(payment {
            debtor_name: payer.map(str::to_owned),
            creditor_name: Some("JANE DOE".to_owned())
        })
        .await?;
    }
    for month in ["2026-07", "2026-08", "2026-09", "2026-10"] {
        for (on, amount) in [
            ("03", -6200),
            ("09", -4800),
            ("16", -7100),
            ("23", -5300),
            ("30", -3900),
        ] {
            let date = format!("{month}-{on}");
            if date.as_str() < "2026-10-10" {
                charge(&account, &date, amount, &format!("MERCADONA {on}"), Some(&groceries)).await?;
            }
        }
    }
    let plan = plan::build(&user, space_of(&user), None, 12, day("2026-10-10")).await?;

    Ok(SalaryScenario {
        user,
        account,
        salary,
        groceries,
        plan,
    })
}

#[laravel::test]
async fn salary_scenario_projects_the_salary_every_month_whatever_its_description_and_payer(
    app: Application,
) -> laravel::Result<()> {
    let scenario = salary_scenario(&app).await?;

    // The July payment, whose median is nothing, isn't among the incomes either.
    let incomes: Vec<&CategoryEstimate> = scenario
        .plan
        .category_estimates
        .iter()
        .filter(|estimate| estimate.is_income())
        .collect();
    assert!(scenario.plan.items.is_empty());
    assert_eq!(incomes.len(), 12);
    for estimate in incomes {
        assert_eq!(estimate.account_id, scenario.account.id);
        assert_eq!(estimate.category_id, Some(scenario.salary.id));
        assert_eq!(
            (estimate.amount, estimate.day),
            (287_000, Some(27)),
            "{}",
            estimate.month
        );
    }

    Ok(())
}

#[laravel::test]
async fn salary_scenario_spreads_the_groceries_and_lets_the_balance_grow(app: Application) -> laravel::Result<()> {
    let scenario = salary_scenario(&app).await?;

    let groceries = scenario
        .plan
        .category_estimates
        .iter()
        .find(|estimate| estimate.category_id == Some(scenario.groceries.id) && estimate.month == "2026-11")
        .expect("November's groceries");
    assert_eq!(groceries.amount, 27_300);
    let bought_on: Vec<usize> = groceries
        .profile
        .iter()
        .flatten()
        .enumerate()
        .filter(|(_, share)| **share != 0)
        .map(|(index, _)| index)
        .collect();
    assert_eq!(bought_on, [2, 8, 15, 22, 29]);

    let projected = projected_months(&scenario.plan.input);
    let months = &projected[&scenario.account.id.to_string()];
    let november = &months[1];
    assert_eq!(november.month, "2026-11");
    assert_eq!((november.income, november.expenses), (287_000, 27_300));
    assert_eq!(november.min_date, Some(day("2026-11-23")));
    let closes = closes(months);
    assert_eq!(closes.len(), 12);
    assert!(
        closes.windows(2).all(|pair| pair[1] - pair[0] == 287_000 - 27_300),
        "{closes:?}"
    );
    assert!(months.iter().all(|month| month.min > 0));

    Ok(())
}

/// `ForecastRealCaseScenarioTest`: the account the salary is moved on to every month has no income
/// of its own.
#[laravel::test]
async fn salary_scenario_projects_no_income_where_the_salary_is_moved_to(app: Application) -> laravel::Result<()> {
    let SalaryScenario {
        user, account, salary, ..
    } = salary_scenario(&app).await?;
    let daily = checking(&user).await?;
    balance_on(&daily, "2026-10-09", 300_000).await?;
    let transfers = category_of(&user, CategoryType::Transfer, None, Some("Transfers")).await?;
    for month in ["2026-07", "2026-08", "2026-09", "2026-10"] {
        let on = format!("{month}-02");
        charge(&account, &on, -172_000, "TRANSFERENCIA A DAILY", Some(&transfers)).await?;
        charge(&daily, &on, 172_000, "TRANSFERENCIA DESDE PAYROLL", Some(&transfers)).await?;
    }

    let plan = plan::build(&user, space_of(&user), None, 12, day("2026-10-10")).await?;

    let incomes: Vec<&CategoryEstimate> = plan
        .category_estimates
        .iter()
        .filter(|estimate| estimate.is_income())
        .collect();
    assert_eq!(incomes.len(), 12);
    for estimate in incomes {
        assert_eq!(
            (estimate.account_id, estimate.category_id),
            (account.id, Some(salary.id))
        );
        assert_eq!(
            (estimate.amount, estimate.day),
            (287_000, Some(27)),
            "{}",
            estimate.month
        );
    }

    Ok(())
}
