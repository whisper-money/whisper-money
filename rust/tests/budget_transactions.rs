//! `App\Services\BudgetTransactionService`, the listeners that run it on a transaction's events
//! and the budget jobs (`BudgetTransactionServiceTest.php`, `CatchAllBudgetTest.php`,
//! `BudgetSnapshotCurrencyTest.php`, `BudgetHistoricalAssignmentTest.php`,
//! `Listeners/AssignTransactionToBudgetTest.php`).

use app::enums::CategoryType;
use app::events::{TransactionCreated, TransactionDeleted, TransactionUpdated};
use app::jobs::{AssignHistoricalTransactionsToBudget, ReassignTransactionsToBudgets, RebuildCatchAllBudgetPeriods};
use app::models::{Account, Budget, BudgetPeriod, BudgetTransaction, Category, ExchangeRate, Label, Transaction, User};
use app::services::budget_transactions::BudgetTransactions;
use laravel::http::client;
use laravel::model::{create, update};
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::{Date, date};
use serde_json::json;

const TODAY: Date = date(2026, 10, 15);

struct Owner {
    user: User,
    account: Account,
}

async fn an_owner(app: &Application) -> laravel::Result<Owner> {
    app.travel_to("2026-10-15T12:00:00Z".parse::<Timestamp>()?);
    let user = create!(User::factory() { currency_code: "USD" }).await?;
    let account = create!(Account::factory() { user_id: user.id, currency_code: "USD" }).await?;

    Ok(Owner { user, account })
}

async fn category(owner: &Owner, kind: CategoryType) -> laravel::Result<Category> {
    create!(Category::factory() { user_id: owner.user.id, r#type: kind }).await
}

async fn label(owner: &Owner) -> laravel::Result<Label> {
    create!(Label::factory() { user_id: owner.user.id }).await
}

async fn spend(owner: &Owner, category: Option<&Category>, day: Date, amount: i64) -> laravel::Result<Transaction> {
    create!(Transaction::factory() {
        user_id: owner.user.id,
        account_id: owner.account.id,
        category_id: category.map(|category| category.id),
        transaction_date: day,
        amount,
        currency_code: owner.account.currency_code.clone(),
    })
    .await
}

/// A budget over `categories` and `labels`, with one period from 30 days ago to 30 days ahead.
async fn tracking(owner: &Owner, categories: &[&Category], labels: &[&Label]) -> laravel::Result<BudgetPeriod> {
    let budget = create!(Budget::factory() { user_id: owner.user.id }).await?;
    budget
        .categories()
        .attach(categories.iter().map(|category| category.id).collect::<Vec<_>>())
        .await?;
    budget
        .labels()
        .attach(labels.iter().map(|label| label.id).collect::<Vec<_>>())
        .await?;

    around_today(&budget).await
}

async fn around_today(budget: &Budget) -> laravel::Result<BudgetPeriod> {
    create!(BudgetPeriod::factory() {
        budget_id: budget.id,
        start_date: date(2026, 9, 15),
        end_date: date(2026, 11, 14),
    })
    .await
}

async fn catch_all(owner: &Owner) -> laravel::Result<BudgetPeriod> {
    let budget = create!(Budget::factory().catch_all() { user_id: owner.user.id }).await?;

    around_today(&budget).await
}

async fn snapshot(transaction: &Transaction, period: &BudgetPeriod) -> laravel::Result<Option<i64>> {
    BudgetTransaction::query()
        .filter(
            BudgetTransaction::transaction_id.eq(transaction.id) & BudgetTransaction::budget_period_id.eq(period.id),
        )
        .value(BudgetTransaction::amount)
        .await
}

async fn period_ids_of(transaction: &Transaction) -> laravel::Result<Vec<Uuid>> {
    BudgetTransaction::query()
        .filter(BudgetTransaction::transaction_id.eq(transaction.id))
        .pluck(BudgetTransaction::budget_period_id)
        .await
}

async fn assign(transaction: &Transaction) -> laravel::Result<()> {
    BudgetTransactions::default()
        .assign_transaction(transaction.clone(), true)
        .await
}

async fn backfill(period: &BudgetPeriod) -> laravel::Result<usize> {
    BudgetTransactions::default()
        .assign_historical_transactions_to_period(period)
        .await
}

#[laravel::test]
async fn a_backfill_records_the_owners_live_transactions_in_its_dates(app: Application) -> laravel::Result<()> {
    let owner = an_owner(&app).await?;
    let groceries = category(&owner, CategoryType::Expense).await?;
    let mut inside = Vec::new();
    for days_ago in 1..=5 {
        inside.push(
            spend(
                &owner,
                Some(&groceries),
                TODAY.saturating_sub(laravel::time::ToSpan::days(days_ago)),
                -1_000,
            )
            .await?,
        );
    }
    spend(&owner, Some(&groceries), date(2026, 4, 15), -1_000).await?;
    spend(&owner, Some(&groceries), date(2027, 4, 15), -1_000).await?;
    let mut deleted = spend(&owner, Some(&groceries), TODAY, -5_000).await?;
    update!(deleted {
        deleted_at: Some(laravel::now().timestamp())
    })
    .await?;
    let someone_else = an_owner(&app).await?;
    spend(&someone_else, Some(&groceries), TODAY, -1_000).await?;
    let period = tracking(&owner, &[&groceries], &[]).await?;

    assert_eq!(backfill(&period).await?, 5);
    assert_eq!(snapshot(&deleted, &period).await?, None);
    assert_eq!(snapshot(&inside[0], &period).await?, Some(1_000));
    assert_eq!(backfill(&period).await?, 0);

    Ok(())
}

#[laravel::test]
async fn snapshots_hold_the_negated_amount_so_refunds_reduce_spending(app: Application) -> laravel::Result<()> {
    let owner = an_owner(&app).await?;
    let groceries = category(&owner, CategoryType::Expense).await?;
    let expense = spend(&owner, Some(&groceries), date(2026, 10, 10), -5_000).await?;
    let refund = spend(&owner, Some(&groceries), date(2026, 10, 12), 1_000).await?;
    let period = tracking(&owner, &[&groceries], &[]).await?;

    backfill(&period).await?;
    let late_refund = spend(&owner, Some(&groceries), TODAY, 2_000).await?;
    assign(&late_refund).await?;

    assert_eq!(snapshot(&expense, &period).await?, Some(5_000));
    assert_eq!(snapshot(&refund, &period).await?, Some(-1_000));
    assert_eq!(snapshot(&late_refund, &period).await?, Some(-2_000));
    assert_eq!(period.spent_amount().await?, 2_000);

    Ok(())
}

#[laravel::test]
async fn a_backfill_pools_what_the_budget_tracks_by_category_child_category_and_label(
    app: Application,
) -> laravel::Result<()> {
    let owner = an_owner(&app).await?;
    let (food, rent) = (
        category(&owner, CategoryType::Expense).await?,
        category(&owner, CategoryType::Expense).await?,
    );
    let groceries = Category::factory().child_of(&food).create().await?;
    let other = category(&owner, CategoryType::Expense).await?;
    let (trip, unrelated) = (label(&owner).await?, label(&owner).await?);
    let tracked = [
        spend(&owner, Some(&food), TODAY, -1_000).await?,
        spend(&owner, Some(&groceries), TODAY, -2_000).await?,
        spend(&owner, Some(&rent), TODAY, -3_000).await?,
        spend(&owner, Some(&other), TODAY, -4_000).await?,
    ];
    tracked[3].attach_labels([trip.id, unrelated.id]).await?;
    let untracked = spend(&owner, Some(&other), TODAY, -9_000).await?;
    untracked.attach_labels([unrelated.id]).await?;
    let period = tracking(&owner, &[&food, &rent], &[&trip]).await?;

    assert_eq!(backfill(&period).await?, 4);
    assert_eq!(period.spent_amount().await?, 10_000);
    assert_eq!(snapshot(&untracked, &period).await?, None);

    Ok(())
}

#[laravel::test]
async fn assigning_follows_the_transaction_to_its_budgets_and_converges_the_amount(
    app: Application,
) -> laravel::Result<()> {
    let owner = an_owner(&app).await?;
    let (old, new) = (
        category(&owner, CategoryType::Expense).await?,
        category(&owner, CategoryType::Expense).await?,
    );
    let (old_period, new_period) = (
        tracking(&owner, &[&old], &[]).await?,
        tracking(&owner, &[&new], &[]).await?,
    );
    let mut transaction = spend(&owner, Some(&old), TODAY, -1_000).await?;

    assign(&transaction).await?;
    assign(&transaction).await?;
    assert_eq!(period_ids_of(&transaction).await?, [old_period.id]);
    let original = BudgetTransaction::query()
        .filter(BudgetTransaction::transaction_id.eq(transaction.id))
        .first_or_fail()
        .await?;

    update!(transaction { amount: -2_500_i64 }).await?;
    assign(&transaction).await?;
    let refreshed = BudgetTransaction::query()
        .filter(BudgetTransaction::transaction_id.eq(transaction.id))
        .first_or_fail()
        .await?;
    assert_eq!((refreshed.id, refreshed.amount), (original.id, 2_500));

    update!(transaction {
        category_id: Some(new.id)
    })
    .await?;
    assign(&transaction).await?;
    assert_eq!(period_ids_of(&transaction).await?, [new_period.id]);

    update!(BudgetTransaction::query().filter(BudgetTransaction::transaction_id.eq(transaction.id)) { amount: 999_i64 }).await?;
    backfill(&new_period).await?;
    assert_eq!(snapshot(&transaction, &new_period).await?, Some(2_500));

    Ok(())
}

#[laravel::test]
async fn assigning_writes_nothing_when_no_budget_matches(app: Application) -> laravel::Result<()> {
    let owner = an_owner(&app).await?;
    let transaction = spend(
        &owner,
        Some(&category(&owner, CategoryType::Expense).await?),
        TODAY,
        -1_000,
    )
    .await?;

    assign(&transaction).await?;

    assert_eq!(BudgetTransaction::query().count().await?, 0);

    Ok(())
}

#[laravel::test]
async fn a_child_category_transaction_matches_a_budget_tracking_the_parent(app: Application) -> laravel::Result<()> {
    let owner = an_owner(&app).await?;
    let parent = category(&owner, CategoryType::Expense).await?;
    let child = Category::factory().child_of(&parent).create().await?;
    let period = tracking(&owner, &[&parent], &[]).await?;
    let transaction = spend(&owner, Some(&child), TODAY, -1_500).await?;

    assign(&transaction).await?;

    assert_eq!(snapshot(&transaction, &period).await?, Some(1_500));

    Ok(())
}

#[laravel::test]
async fn an_archived_budget_takes_in_nothing_new_and_hands_it_to_the_catch_all(
    app: Application,
) -> laravel::Result<()> {
    let owner = an_owner(&app).await?;
    let groceries = category(&owner, CategoryType::Expense).await?;
    let trip = label(&owner).await?;
    let (mut by_category, mut by_label) = (
        tracking(&owner, &[&groceries], &[])
            .await?
            .budget()
            .first_or_fail()
            .await?,
        tracking(&owner, &[], &[&trip]).await?.budget().first_or_fail().await?,
    );
    let archived_at = Some(laravel::now().timestamp());
    update!(by_category { archived_at }).await?;
    update!(by_label { archived_at }).await?;
    let labelled = spend(&owner, None, TODAY, -1_000).await?;
    labelled.attach_labels([trip.id]).await?;
    let categorized = spend(&owner, Some(&groceries), TODAY, -1_000).await?;

    assign(&labelled).await?;
    assign(&categorized).await?;
    assert_eq!(period_ids_of(&labelled).await?, Vec::<Uuid>::new());
    assert_eq!(period_ids_of(&categorized).await?, Vec::<Uuid>::new());

    let catch_all = catch_all(&owner).await?;
    assign(&categorized).await?;
    assert_eq!(period_ids_of(&categorized).await?, [catch_all.id]);

    Ok(())
}

#[laravel::test]
async fn a_transaction_on_the_period_last_day_belongs_to_it(app: Application) -> laravel::Result<()> {
    let owner = an_owner(&app).await?;
    let groceries = category(&owner, CategoryType::Expense).await?;
    let budget = create!(Budget::factory() { user_id: owner.user.id }).await?;
    budget.categories().attach(groceries.id).await?;
    let october = create!(BudgetPeriod::factory() {
        budget_id: budget.id,
        start_date: date(2026, 10, 1),
        end_date: date(2026, 10, 31),
    })
    .await?;
    let transaction = spend(&owner, Some(&groceries), date(2026, 10, 31), -2_500).await?;

    assign(&transaction).await?;

    assert_eq!(snapshot(&transaction, &october).await?, Some(2_500));

    Ok(())
}

#[laravel::test]
async fn the_catch_all_absorbs_only_expenses_no_other_budget_tracks(app: Application) -> laravel::Result<()> {
    let owner = an_owner(&app).await?;
    let catch_all = catch_all(&owner).await?;
    let (loose, tracked_parent) = (
        category(&owner, CategoryType::Expense).await?,
        category(&owner, CategoryType::Expense).await?,
    );
    let tracked_child = Category::factory().child_of(&tracked_parent).create().await?;
    let salary = category(&owner, CategoryType::Income).await?;
    let (claimed_label, free_label) = (label(&owner).await?, label(&owner).await?);
    let tracked = tracking(&owner, &[&tracked_parent], &[&claimed_label]).await?;

    let absorbed = spend(&owner, Some(&loose), TODAY, -1_000).await?;
    absorbed.attach_labels([free_label.id]).await?;
    let child_of_tracked = spend(&owner, Some(&tracked_child), TODAY, -1_000).await?;
    let labelled = spend(&owner, Some(&loose), TODAY, -1_000).await?;
    labelled.attach_labels([claimed_label.id]).await?;
    let income = spend(&owner, Some(&salary), TODAY, 5_000).await?;
    let uncategorized = spend(&owner, None, TODAY, -1_000).await?;

    for transaction in [&absorbed, &child_of_tracked, &labelled, &income, &uncategorized] {
        assign(transaction).await?;
    }

    assert_eq!(period_ids_of(&absorbed).await?, [catch_all.id]);
    assert_eq!(snapshot(&absorbed, &catch_all).await?, Some(1_000));
    assert_eq!(period_ids_of(&child_of_tracked).await?, [tracked.id]);
    assert_eq!(period_ids_of(&labelled).await?, [tracked.id]);
    assert_eq!(period_ids_of(&income).await?, Vec::<Uuid>::new());
    assert_eq!(period_ids_of(&uncategorized).await?, Vec::<Uuid>::new());

    Ok(())
}

#[laravel::test]
async fn a_label_budget_with_no_period_over_the_catch_all_claims_nothing_there(
    app: Application,
) -> laravel::Result<()> {
    let owner = an_owner(&app).await?;
    let groceries = category(&owner, CategoryType::Expense).await?;
    let trip = label(&owner).await?;
    let early = spend(&owner, Some(&groceries), TODAY.yesterday()?, -1_000).await?;
    early.attach_labels([trip.id]).await?;
    let later_budget = create!(Budget::factory() { user_id: owner.user.id }).await?;
    later_budget.labels().attach(trip.id).await?;
    create!(BudgetPeriod::factory() {
        budget_id: later_budget.id,
        start_date: date(2026, 11, 24),
        end_date: date(2026, 12, 24),
    })
    .await?;
    let catch_all = catch_all(&owner).await?;

    assert_eq!(backfill(&catch_all).await?, 1);

    let live = spend(&owner, Some(&groceries), TODAY, -1_000).await?;
    live.attach_labels([trip.id]).await?;
    assign(&live).await?;
    assert_eq!(period_ids_of(&live).await?, [catch_all.id]);

    Ok(())
}

#[laravel::test]
async fn a_catch_all_backfill_skips_claimed_expenses_and_income(app: Application) -> laravel::Result<()> {
    let owner = an_owner(&app).await?;
    let (loose, claimed) = (
        category(&owner, CategoryType::Expense).await?,
        category(&owner, CategoryType::Expense).await?,
    );
    let salary = category(&owner, CategoryType::Income).await?;
    let trip = label(&owner).await?;
    spend(&owner, Some(&loose), TODAY.yesterday()?, -1_000).await?;
    spend(&owner, Some(&loose), date(2026, 10, 13), -2_000).await?;
    spend(&owner, Some(&claimed), TODAY.yesterday()?, -3_000).await?;
    spend(&owner, Some(&salary), TODAY.yesterday()?, 4_000).await?;
    let labelled = spend(&owner, Some(&loose), TODAY.yesterday()?, -1_000).await?;
    labelled.attach_labels([trip.id]).await?;
    tracking(&owner, &[&claimed], &[&trip]).await?;
    let catch_all = catch_all(&owner).await?;

    assert_eq!(backfill(&catch_all).await?, 2);
    assert_eq!(catch_all.spent_amount().await?, 3_000);

    Ok(())
}

#[laravel::test]
async fn an_archived_catch_all_absorbs_nothing_new(app: Application) -> laravel::Result<()> {
    let owner = an_owner(&app).await?;
    let budget = create!(Budget::factory().catch_all().archived() { user_id: owner.user.id }).await?;
    around_today(&budget).await?;
    let transaction = spend(
        &owner,
        Some(&category(&owner, CategoryType::Expense).await?),
        TODAY,
        -1_000,
    )
    .await?;

    assign(&transaction).await?;

    assert_eq!(period_ids_of(&transaction).await?, Vec::<Uuid>::new());

    Ok(())
}

#[laravel::test]
async fn rebuilding_a_catch_all_period_releases_what_another_budget_claims_now(
    app: Application,
) -> laravel::Result<()> {
    let owner = an_owner(&app).await?;
    let (loose, claimed) = (
        category(&owner, CategoryType::Expense).await?,
        category(&owner, CategoryType::Expense).await?,
    );
    let catch_all = catch_all(&owner).await?;
    let (stays, leaves) = (
        spend(&owner, Some(&loose), TODAY, -1_000).await?,
        spend(&owner, Some(&claimed), TODAY, -2_000).await?,
    );
    assign(&stays).await?;
    assign(&leaves).await?;
    tracking(&owner, &[&claimed], &[]).await?;
    update!(BudgetTransaction::query().filter(BudgetTransaction::transaction_id.eq(stays.id)) { amount: 7_i64 })
        .await?;

    let (released, absorbed) = BudgetTransactions::default()
        .rebuild_catch_all_period(&catch_all)
        .await?;

    assert_eq!((released, absorbed), (1, 0));
    assert_eq!(snapshot(&stays, &catch_all).await?, Some(1_000));
    assert_eq!(snapshot(&leaves, &catch_all).await?, None);

    Ok(())
}

/// 1 EUR buys 2 USD on 10 October: a 100 USD expense weighs 50 EUR.
async fn euro_owner(app: &Application) -> laravel::Result<(Owner, Category)> {
    let mut owner = an_owner(app).await?;
    update!(owner.user { currency_code: "EUR" }).await?;
    update!(owner.account { currency_code: "EUR" }).await?;
    create!(ExchangeRate::factory() { base_currency: "eur", date: date(2026, 10, 10), rates: json!({ "usd": 2.0 }) })
        .await?;
    let groceries = category(&owner, CategoryType::Expense).await?;

    Ok((owner, groceries))
}

async fn in_dollars(owner: &Owner, category: &Category, amount: i64, day: Date) -> laravel::Result<Transaction> {
    create!(Transaction::factory() {
        user_id: owner.user.id,
        account_id: owner.account.id,
        category_id: Some(category.id),
        transaction_date: day,
        amount,
        currency_code: "USD",
    })
    .await
}

#[laravel::test]
async fn snapshots_hold_the_owner_share_in_the_owner_currency(app: Application) -> laravel::Result<()> {
    let _http = client::fake();
    let (mut owner, groceries) = euro_owner(&app).await?;
    update!(owner.account { ownership_percentage: 50_i8 }).await?;
    let tracked = tracking(&owner, &[&groceries], &[]).await?;
    let catch_all_owner_category = category(&owner, CategoryType::Expense).await?;
    let catch_all = catch_all(&owner).await?;

    let shared = in_dollars(&owner, &groceries, -10_000, date(2026, 10, 10)).await?;
    let absorbed = in_dollars(&owner, &catch_all_owner_category, -10_000, date(2026, 10, 10)).await?;
    let unrated = in_dollars(&owner, &groceries, -10_000, date(2026, 10, 12)).await?;
    for transaction in [&shared, &absorbed, &unrated] {
        assign(transaction).await?;
    }

    assert_eq!(snapshot(&shared, &tracked).await?, Some(2_500));
    assert_eq!(snapshot(&absorbed, &catch_all).await?, Some(2_500));
    assert_eq!(snapshot(&unrated, &tracked).await?, Some(5_000));

    Ok(())
}

#[laravel::test]
async fn backfills_and_rebuilds_store_converted_amounts(app: Application) -> laravel::Result<()> {
    let _http = client::fake();
    let (owner, groceries) = euro_owner(&app).await?;
    let tracked = tracking(&owner, &[&groceries], &[]).await?;
    let usd = in_dollars(&owner, &groceries, -10_000, date(2026, 10, 10)).await?;
    let eur = spend(&owner, Some(&groceries), date(2026, 10, 10), -3_000).await?;

    backfill(&tracked).await?;
    assert_eq!(snapshot(&usd, &tracked).await?, Some(5_000));
    assert_eq!(snapshot(&eur, &tracked).await?, Some(3_000));

    let loose = category(&owner, CategoryType::Expense).await?;
    let catch_all = catch_all(&owner).await?;
    let stale = in_dollars(&owner, &loose, -6_000, date(2026, 10, 10)).await?;
    create!(BudgetTransaction::factory() { transaction_id: stale.id, budget_period_id: catch_all.id, amount: 6_000_i64 }).await?;
    BudgetTransactions::default()
        .rebuild_catch_all_period(&catch_all)
        .await?;
    assert_eq!(snapshot(&stale, &catch_all).await?, Some(3_000));

    Ok(())
}

#[laravel::test]
async fn the_listeners_assign_a_created_or_edited_transaction_and_unassign_a_deleted_one(
    app: Application,
) -> laravel::Result<()> {
    let owner = an_owner(&app).await?;
    let (groceries, rent) = (
        category(&owner, CategoryType::Expense).await?,
        category(&owner, CategoryType::Expense).await?,
    );
    let trip = label(&owner).await?;
    let (groceries_period, trip_period) = (
        tracking(&owner, &[&groceries], &[]).await?,
        tracking(&owner, &[], &[&trip]).await?,
    );
    let mut transaction = spend(&owner, Some(&rent), TODAY, -1_000).await?;

    TransactionCreated {
        transaction: transaction.clone(),
    }
    .dispatch()
    .await?;
    assert_eq!(period_ids_of(&transaction).await?, Vec::<Uuid>::new());

    update!(transaction {
        category_id: Some(groceries.id)
    })
    .await?;
    TransactionUpdated {
        transaction: transaction.clone(),
        changed: vec!["category_id".to_owned()],
    }
    .dispatch()
    .await?;
    assert_eq!(period_ids_of(&transaction).await?, [groceries_period.id]);

    transaction.attach_labels([trip.id]).await?;
    TransactionUpdated {
        transaction: transaction.clone(),
        changed: vec!["updated_at".to_owned()],
    }
    .dispatch()
    .await?;
    let mut periods = period_ids_of(&transaction).await?;
    periods.sort_unstable();
    let mut expected = vec![groceries_period.id, trip_period.id];
    expected.sort_unstable();
    assert_eq!(periods, expected);

    TransactionDeleted {
        transaction: transaction.clone(),
    }
    .dispatch()
    .await?;
    assert_eq!(period_ids_of(&transaction).await?, Vec::<Uuid>::new());

    Ok(())
}

#[laravel::test]
async fn the_reassign_job_moves_transactions_whose_labels_changed_without_an_event(
    app: Application,
) -> laravel::Result<()> {
    let owner = an_owner(&app).await?;
    let groceries = category(&owner, CategoryType::Expense).await?;
    let trip = label(&owner).await?;
    let catch_all = catch_all(&owner).await?;
    let transaction = spend(&owner, Some(&groceries), TODAY, -1_000).await?;
    assign(&transaction).await?;
    assert_eq!(period_ids_of(&transaction).await?, [catch_all.id]);
    transaction.attach_labels([trip.id]).await?;
    let trip_period = tracking(&owner, &[], &[&trip]).await?;

    ReassignTransactionsToBudgets {
        transaction_ids: vec![transaction.id],
        notify: false,
    }
    .dispatch()
    .await?;

    assert_eq!(period_ids_of(&transaction).await?, [trip_period.id]);

    Ok(())
}

#[laravel::test]
async fn the_backfill_job_records_the_period_and_clears_its_processing_flag(app: Application) -> laravel::Result<()> {
    let owner = an_owner(&app).await?;
    let groceries = category(&owner, CategoryType::Expense).await?;
    let transaction = spend(&owner, Some(&groceries), TODAY, -1_000).await?;
    let period = tracking(&owner, &[&groceries], &[]).await?;
    let mut period = period;
    update!(period {
        processing_historical: true
    })
    .await?;
    let budget = period.budget().first_or_fail().await?;

    AssignHistoricalTransactionsToBudget {
        budget,
        period: period.clone(),
    }
    .dispatch()
    .await?;
    assert_eq!(snapshot(&transaction, &period).await?, Some(1_000));
    assert!(
        !BudgetPeriod::query()
            .filter(BudgetPeriod::id.eq(period.id))
            .first_or_fail()
            .await?
            .processing_historical
    );

    Ok(())
}

#[laravel::test]
async fn the_catch_all_rebuild_job_rebuilds_the_users_running_catch_all_periods(
    app: Application,
) -> laravel::Result<()> {
    let owner = an_owner(&app).await?;
    let claimed = category(&owner, CategoryType::Expense).await?;
    let catch_all = catch_all(&owner).await?;
    let transaction = spend(&owner, Some(&claimed), TODAY, -1_000).await?;
    assign(&transaction).await?;
    tracking(&owner, &[&claimed], &[]).await?;

    RebuildCatchAllBudgetPeriods {
        user_id: owner.user.id.to_string(),
        from: "2026-10-01".to_owned(),
        to: "2026-10-31".to_owned(),
    }
    .dispatch()
    .await?;

    assert_eq!(snapshot(&transaction, &catch_all).await?, None);
    assert!(
        !BudgetPeriod::query()
            .filter(BudgetPeriod::id.eq(catch_all.id))
            .first_or_fail()
            .await?
            .processing_historical
    );

    Ok(())
}

#[laravel::test]
async fn a_new_account_share_reweighs_foreign_and_same_currency_snapshots_and_rearms_alerts(
    app: Application,
) -> laravel::Result<()> {
    let _http = client::fake();
    let (mut owner, groceries) = euro_owner(&app).await?;
    let mut period = tracking(&owner, &[&groceries], &[]).await?;
    let usd = in_dollars(&owner, &groceries, -10_000, date(2026, 10, 10)).await?;
    let eur = spend(&owner, Some(&groceries), date(2026, 10, 10), -3_333).await?;
    backfill(&period).await?;
    update!(period {
        close_to_limit_notified: true,
        over_limit_notified: true
    })
    .await?;

    for (share, usd_amount, eur_amount) in [(33_i8, 1_650, 1_100), (100, 5_000, 3_333), (33, 1_650, 1_100)] {
        update!(owner.account { ownership_percentage: share }).await?;
        BudgetTransactions::default()
            .reweigh_account_snapshots(&owner.account)
            .await?;

        assert_eq!(snapshot(&usd, &period).await?, Some(usd_amount));
        assert_eq!(snapshot(&eur, &period).await?, Some(eur_amount));
    }
    let period = BudgetPeriod::query()
        .filter(BudgetPeriod::id.eq(period.id))
        .first_or_fail()
        .await?;
    assert!(!period.close_to_limit_notified && !period.over_limit_notified);

    Ok(())
}
