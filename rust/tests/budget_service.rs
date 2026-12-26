//! `App\Services\BudgetService`: creating, archiving and deleting a budget, with the backfills and
//! catch-all rebuilds they queue (`CatchAllBudgetRebuildTest.php`,
//! `BudgetHistoricalAssignmentTest.php`).

use app::enums::{BudgetPeriodType, CashflowBlock, CategoryType, RolloverType};
use app::jobs::{AssignHistoricalTransactionsToBudget, RebuildCatchAllBudgetPeriods};
use app::models::{Account, Budget, BudgetPeriod, BudgetTransaction, Category, Label, Transaction, User};
use app::services::budget_transactions::BudgetTransactions;
use app::services::budgets::{self, NewBudget};
use app::services::period::Period;
use app::services::{budget_periods, cashflow_block};
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::{Date, date};

struct Owner {
    user: User,
    account: Account,
    category: Category,
    label: Label,
}

async fn an_owner(app: &Application, now: &str) -> laravel::Result<Owner> {
    app.travel_to(now.parse::<Timestamp>()?);
    let user = create!(User::factory() { currency_code: "USD" }).await?;
    let account = create!(Account::factory() { user_id: user.id, currency_code: "USD" }).await?;
    let category = create!(Category::factory() { user_id: user.id, r#type: CategoryType::Expense }).await?;
    let label = create!(Label::factory() { user_id: user.id }).await?;

    Ok(Owner {
        user,
        account,
        category,
        label,
    })
}

/// A budget created the way the app creates one, its history backfilled by the (sync) queue.
async fn create_budget(
    owner: &Owner,
    period_type: BudgetPeriodType,
    category_ids: &[Uuid],
    label_ids: &[Uuid],
    is_catch_all: bool,
) -> laravel::Result<Budget> {
    budgets::create(
        &owner.user,
        NewBudget {
            name: if is_catch_all { "Everything else" } else { "Tracked" }.to_owned(),
            period_type,
            period_start_day: Some(1),
            rollover_type: RolloverType::Reset,
            expense_type: Default::default(),
            is_catch_all,
        },
        100_000,
        category_ids,
        label_ids,
    )
    .await
}

async fn yearly_catch_all(owner: &Owner) -> laravel::Result<BudgetPeriod> {
    let mut budget = create_budget(owner, BudgetPeriodType::Yearly, &[], &[], true).await?;

    Ok(budget.current_period().await?.expect("a current period"))
}

async fn expense(
    owner: &Owner,
    category: &Category,
    day: Date,
    amount: i64,
    label: Option<&Label>,
) -> laravel::Result<Transaction> {
    let transaction = create!(Transaction::factory() {
        user_id: owner.user.id,
        account_id: owner.account.id,
        category_id: Some(category.id),
        transaction_date: day,
        amount,
        currency_code: "USD",
    })
    .await?;
    if let Some(label) = label {
        transaction.attach_labels([label.id]).await?;
    }
    let fresh = Transaction::query()
        .filter(Transaction::id.eq(transaction.id))
        .with((Transaction::labels, Transaction::account))
        .first_or_fail()
        .await?;
    BudgetTransactions::default().assign_transaction(fresh, true).await?;

    Ok(transaction)
}

async fn period_transaction_ids(period: &BudgetPeriod) -> laravel::Result<Vec<Uuid>> {
    BudgetTransaction::query()
        .filter(BudgetTransaction::budget_period_id.eq(period.id))
        .pluck(BudgetTransaction::transaction_id)
        .await
}

async fn budget_transaction_ids(budget: &Budget) -> laravel::Result<Vec<Uuid>> {
    let mut ids: Vec<Uuid> = BudgetTransaction::query()
        .filter(BudgetTransaction::budget_period.exists_where(BudgetPeriod::budget_id.eq(budget.id)))
        .pluck(BudgetTransaction::transaction_id)
        .await?;
    ids.sort_unstable();

    Ok(ids)
}

#[laravel::test]
async fn creating_a_budget_takes_its_expenses_out_of_the_catch_all(app: Application) -> laravel::Result<()> {
    for by_label in [false, true] {
        let owner = an_owner(&app, "2026-10-15T12:00:00Z").await?;
        let catch_all = yearly_catch_all(&owner).await?;
        let label = by_label.then_some(&owner.label);
        let transaction = expense(&owner, &owner.category, date(2026, 10, 5), -1_000, label).await?;
        assert_eq!(period_transaction_ids(&catch_all).await?, vec![transaction.id]);

        let budget = if by_label {
            create_budget(&owner, BudgetPeriodType::Monthly, &[], &[owner.label.id], false).await?
        } else {
            create_budget(&owner, BudgetPeriodType::Monthly, &[owner.category.id], &[], false).await?
        };

        assert!(period_transaction_ids(&catch_all).await?.is_empty());
        assert_eq!(budget_transaction_ids(&budget).await?, vec![transaction.id]);
        let catch_all = BudgetPeriod::query()
            .filter(BudgetPeriod::id.eq(catch_all.id))
            .first_or_fail()
            .await?;
        assert!(!catch_all.processing_historical);
    }

    Ok(())
}

#[laravel::test]
async fn creating_a_catch_all_budget_does_not_queue_a_catch_all_rebuild(app: Application) -> laravel::Result<()> {
    let owner = an_owner(&app, "2026-10-15T12:00:00Z").await?;
    let queue = laravel::queue::fake();

    create_budget(&owner, BudgetPeriodType::Yearly, &[], &[], true).await?;

    queue.assert_not_pushed::<RebuildCatchAllBudgetPeriods>();

    Ok(())
}

#[laravel::test]
async fn budgets_of_different_periods_tracking_the_same_categories_each_count_the_expense(
    app: Application,
) -> laravel::Result<()> {
    let owner = an_owner(&app, "2026-10-15T12:00:00Z").await?;
    let catch_all = yearly_catch_all(&owner).await?;
    let garage = create!(Category::factory() { user_id: owner.user.id, r#type: CategoryType::Expense }).await?;
    let rent = expense(&owner, &owner.category, date(2026, 10, 1), -80_000, None).await?;
    let parking = expense(&owner, &garage, date(2026, 10, 2), -9_000, None).await?;

    let tracked = [owner.category.id, garage.id];
    let monthly = create_budget(&owner, BudgetPeriodType::Monthly, &tracked, &[], false).await?;
    let mut yearly = create_budget(&owner, BudgetPeriodType::Yearly, &tracked, &[], false).await?;

    let mut both = vec![rent.id, parking.id];
    both.sort_unstable();
    assert_eq!(budget_transaction_ids(&monthly).await?, both);
    assert_eq!(budget_transaction_ids(&yearly).await?, both);
    assert!(
        !yearly
            .current_period()
            .await?
            .expect("a current period")
            .processing_historical
    );
    assert!(period_transaction_ids(&catch_all).await?.is_empty());

    let later = expense(&owner, &garage, date(2026, 10, 10), -1_000, None).await?;
    assert!(budget_transaction_ids(&monthly).await?.contains(&later.id));
    assert!(budget_transaction_ids(&yearly).await?.contains(&later.id));
    assert!(period_transaction_ids(&catch_all).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn a_biweekly_budget_counts_a_spend_in_its_previous_period_once(app: Application) -> laravel::Result<()> {
    let owner = an_owner(&app, "2026-08-20T09:00:00Z").await?;
    let transaction = create!(Transaction::factory() {
        user_id: owner.user.id,
        account_id: owner.account.id,
        category_id: Some(owner.category.id),
        transaction_date: date(2026, 8, 18),
        amount: -5_000,
        currency_code: "USD",
    })
    .await?;

    let budget = budgets::create(
        &owner.user,
        NewBudget {
            name: "Fortnightly".to_owned(),
            period_type: BudgetPeriodType::Biweekly,
            period_start_day: Some(0),
            rollover_type: RolloverType::Reset,
            expense_type: Default::default(),
            is_catch_all: false,
        },
        100_000,
        &[owner.category.id],
        &[],
    )
    .await?;

    let rows = BudgetTransaction::query()
        .filter(
            BudgetTransaction::transaction_id.eq(transaction.id)
                & BudgetTransaction::budget_period.exists_where(BudgetPeriod::budget_id.eq(budget.id)),
        )
        .count()
        .await?;
    assert_eq!(rows, 1);

    Ok(())
}

#[laravel::test]
async fn archiving_a_budget_hands_the_catch_all_what_is_dated_from_the_archive_day_on(
    app: Application,
) -> laravel::Result<()> {
    let owner = an_owner(&app, "2026-10-15T12:00:00Z").await?;
    let catch_all = yearly_catch_all(&owner).await?;
    let mut budget = create_budget(&owner, BudgetPeriodType::Monthly, &[owner.category.id], &[], false).await?;
    let before = expense(&owner, &owner.category, date(2026, 10, 5), -1_000, None).await?;
    let after = expense(&owner, &owner.category, date(2026, 10, 20), -2_000, None).await?;
    assert_eq!(BudgetTransactions::count_from_archive_day(&budget).await?, 0);

    budgets::archive(&mut budget).await?;

    assert_eq!(budget_transaction_ids(&budget).await?, vec![before.id]);
    assert_eq!(BudgetTransactions::count_from_archive_day(&budget).await?, 0);
    assert_eq!(period_transaction_ids(&catch_all).await?, vec![after.id]);

    budgets::delete(&mut budget).await?;
    let mut released = period_transaction_ids(&catch_all).await?;
    released.sort_unstable();
    let mut both = vec![before.id, after.id];
    both.sort_unstable();
    assert_eq!(released, both);

    Ok(())
}

#[laravel::test]
async fn the_rebuild_command_heals_a_double_counted_catch_all_leaving_it_alone_on_a_dry_run(
    app: Application,
) -> laravel::Result<()> {
    let mail = laravel::mail::fake();
    let owner = an_owner(&app, "2026-10-15T12:00:00Z").await?;
    let catch_all = yearly_catch_all(&owner).await?;
    let claimed = expense(&owner, &owner.category, date(2026, 10, 5), -1_000, None).await?;
    let archived_category =
        create!(Category::factory() { user_id: owner.user.id, r#type: CategoryType::Expense }).await?;
    let mut archived = create_budget(&owner, BudgetPeriodType::Monthly, &[archived_category.id], &[], false).await?;
    let after_archive = expense(&owner, &archived_category, date(2026, 10, 20), -1_000, None).await?;
    // Archived the old way, still holding what is dated from its archive day on.
    update!(archived {
        archived_at: Some(laravel::now())
    })
    .await?;

    // The state the bug left behind: a budget created without releasing the catch-all's copy,
    // and an expense the catch-all never picked up.
    let budget = create_budget(&owner, BudgetPeriodType::Monthly, &[owner.category.id], &[], false).await?;
    create!(BudgetTransaction {
        budget_period_id: catch_all.id,
        transaction_id: claimed.id,
        amount: 1_000_i64
    })
    .await?;
    let other = create!(Category::factory() { user_id: owner.user.id, r#type: CategoryType::Expense }).await?;
    let missed = expense(&owner, &other, date(2026, 10, 6), -1_000, None).await?;
    BudgetTransaction::query()
        .filter(BudgetTransaction::transaction_id.eq(missed.id))
        .delete()
        .await?;
    let sorted = |mut ids: Vec<Uuid>| {
        ids.sort_unstable();
        ids
    };
    assert_eq!(
        sorted(period_transaction_ids(&catch_all).await?),
        sorted(vec![claimed.id, after_archive.id])
    );

    app.command("budgets:rebuild-catch-all --dry-run")
        .await
        .assert_successful()
        .assert_error_output_contains(
            "1 transaction(s) dated from an archive day on would be dropped from archived budgets",
        )
        .assert_error_output_contains("1 transaction(s) would be released, 1 would be absorbed");
    assert_eq!(
        sorted(period_transaction_ids(&catch_all).await?),
        sorted(vec![claimed.id, after_archive.id])
    );
    assert_eq!(budget_transaction_ids(&archived).await?, vec![after_archive.id]);

    app.command_args(["budgets:rebuild-catch-all", "--user", owner.user.email.as_str()])
        .await
        .assert_successful();
    assert_eq!(
        sorted(period_transaction_ids(&catch_all).await?),
        sorted(vec![missed.id, after_archive.id])
    );
    assert_eq!(budget_transaction_ids(&budget).await?, vec![claimed.id]);
    assert!(budget_transaction_ids(&archived).await?.is_empty());
    mail.assert_nothing_sent();

    Ok(())
}

#[laravel::test]
async fn the_rebuild_command_refuses_an_unknown_user(app: Application) -> laravel::Result<()> {
    app.command("budgets:rebuild-catch-all --user nobody@example.com")
        .await
        .assert_failed();

    Ok(())
}

#[laravel::test]
async fn budget_backfills_skip_the_queue_the_bank_syncs_fill(app: Application) -> laravel::Result<()> {
    let owner = an_owner(&app, "2026-10-15T12:00:00Z").await?;
    let queue = laravel::queue::fake();

    create_budget(&owner, BudgetPeriodType::Yearly, &[owner.category.id], &[], false).await?;

    queue.assert_pushed_where::<AssignHistoricalTransactionsToBudget>(|job| job.queue() == "budgets");
    queue.assert_pushed_where::<RebuildCatchAllBudgetPeriods>(|job| job.queue() == "budgets");

    Ok(())
}

#[laravel::test]
async fn a_label_budget_claims_an_expense_over_the_whole_catch_all_period_it_overlaps(
    app: Application,
) -> laravel::Result<()> {
    let owner = an_owner(&app, "2026-10-15T12:00:00Z").await?;
    let catch_all = yearly_catch_all(&owner).await?;
    // Its periods only start in September, but they overlap the yearly catch-all.
    let budget = create_budget(&owner, BudgetPeriodType::Monthly, &[], &[owner.label.id], false).await?;

    let march = expense(&owner, &owner.category, date(2026, 3, 10), -1_000, Some(&owner.label)).await?;

    assert!(period_transaction_ids(&catch_all).await?.is_empty());
    assert!(budget_transaction_ids(&budget).await?.is_empty());

    // The single-transaction path agrees with the catch-all rebuild.
    BudgetTransactions::default()
        .rebuild_catch_all_period(&catch_all)
        .await?;

    assert!(!period_transaction_ids(&catch_all).await?.contains(&march.id));

    Ok(())
}

#[laravel::test]
async fn the_catch_all_spends_what_the_cashflow_general_block_counts_over_the_same_range(
    app: Application,
) -> laravel::Result<()> {
    let owner = an_owner(&app, "2026-10-15T12:00:00Z").await?;
    let other = create!(Category::factory() { user_id: owner.user.id, r#type: CategoryType::Expense }).await?;

    // Absorbed before any other budget existed, some of it claimed later on.
    let catch_all = yearly_catch_all(&owner).await?;
    expense(&owner, &owner.category, date(2026, 2, 10), -1_500, None).await?;
    expense(&owner, &other, date(2026, 3, 10), -2_000, Some(&owner.label)).await?;
    expense(&owner, &other, date(2026, 4, 10), -2_500, None).await?;

    create_budget(&owner, BudgetPeriodType::Monthly, &[owner.category.id], &[], false).await?;
    create_budget(&owner, BudgetPeriodType::Monthly, &[], &[owner.label.id], false).await?;

    expense(&owner, &owner.category, date(2026, 10, 2), -3_000, None).await?;
    expense(&owner, &other, date(2026, 10, 3), -3_500, Some(&owner.label)).await?;
    expense(&owner, &other, date(2026, 10, 4), -4_000, None).await?;

    let year = Period::new(date(2026, 1, 1), date(2026, 12, 31));
    let general: Vec<i64> = Transaction::query()
        .filter(cashflow_block::condition(CashflowBlock::General, owner.user.id, year).await?)
        .pluck(Transaction::amount)
        .await?;

    assert_eq!(catch_all.spent_amount().await?, 6_500);
    assert_eq!(general.iter().sum::<i64>(), -6_500);

    Ok(())
}

#[laravel::test]
async fn a_backfill_out_of_tries_stops_the_budget_page_spinning(app: Application) -> laravel::Result<()> {
    let owner = an_owner(&app, "2026-10-15T12:00:00Z").await?;
    let mut budget = create!(Budget::factory() { user_id: owner.user.id }).await?;
    budget.categories().attach(owner.category.id).await?;
    let period = budget_periods::generate_period(&mut budget, Some(100_000), None, true).await?;
    assert!(period.processing_historical);
    laravel::db::manager().before_executing(|query| {
        if query.sql.contains("from `transactions`") {
            return Err(laravel::Error::msg("Deadlock"));
        }

        Ok(())
    });

    let job = AssignHistoricalTransactionsToBudget {
        budget,
        period: period.clone(),
    };
    // The queue runs it here and, on its failure, what a worker runs once it is out of tries.
    let failed = job.dispatch().await;

    assert!(failed.is_err(), "the backfill failed");
    let period = BudgetPeriod::query()
        .filter(BudgetPeriod::id.eq(period.id))
        .first_or_fail()
        .await?;
    assert!(!period.processing_historical);

    Ok(())
}
