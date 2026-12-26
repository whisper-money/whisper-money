//! `App\Services\BudgetTransactionService`, the listeners that run it on a transaction's events
//! and the budget jobs (`BudgetTransactionServiceTest.php`, `CatchAllBudgetTest.php`,
//! `BudgetSnapshotCurrencyTest.php`, `BudgetHistoricalAssignmentTest.php`,
//! `Listeners/AssignTransactionToBudgetTest.php`).

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use app::enums::CategoryType;
use app::events::{TransactionCreated, TransactionDeleted, TransactionUpdated};
use app::jobs::{AssignHistoricalTransactionsToBudget, ReassignTransactionsToBudgets, RebuildCatchAllBudgetPeriods};
use app::mail::BudgetNotificationEmail;
use app::models::{Account, Budget, BudgetPeriod, BudgetTransaction, Category, ExchangeRate, Label, Transaction, User};
use app::services::budget_transactions::BudgetTransactions;
use laravel::db;
use laravel::http::client;
use laravel::mail;
use laravel::model::{create, update};
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::{Date, date};
use serde_json::json;

use crate::support::QueryLog;
use crate::support::logs::Logs;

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

/// `ReassignTransactionsToBudgets` over `transactions`, without its emails.
async fn reassign(transactions: &[&Transaction]) -> laravel::Result<()> {
    ReassignTransactionsToBudgets {
        transaction_ids: transactions.iter().map(|transaction| transaction.id).collect(),
        notify: false,
    }
    .dispatch()
    .await?;

    Ok(())
}

async fn sorted_period_ids_of(transaction: &Transaction) -> laravel::Result<Vec<Uuid>> {
    let mut ids = period_ids_of(transaction).await?;
    ids.sort_unstable();

    Ok(ids)
}

/// How many of `queries` start with `prefix`, quotes aside.
fn starting_with(queries: &[String], prefix: &str) -> usize {
    queries
        .iter()
        .filter(|sql| sql.replace('`', "").to_lowercase().starts_with(prefix))
        .count()
}

/// The reads of a user's whole category tree, not the loads of the transactions' own categories.
fn category_tree_reads(queries: &[String]) -> usize {
    queries
        .iter()
        .map(|sql| sql.replace('`', "").to_lowercase())
        .filter(|sql| sql.contains("from categories") && sql.contains("user_id = ?"))
        .count()
}

#[laravel::test]
async fn a_backfill_with_no_transactions_records_nothing(app: Application) -> laravel::Result<()> {
    let owner = an_owner(&app).await?;
    let groceries = category(&owner, CategoryType::Expense).await?;
    let period = tracking(&owner, &[&groceries], &[]).await?;

    assert_eq!(backfill(&period).await?, 0);

    Ok(())
}

/// Locking the transactions fails `times` times with a lock timeout, then works. It is retried as a
/// deadlock is, which would also undo the test's own transaction. Returns how many were tried.
async fn lock_timeouts(times: usize) -> laravel::Result<Arc<AtomicUsize>> {
    let error = db::default_connection()?
        .query("signal sqlstate 'HY000' set mysql_errno = 1205, message_text = 'Lock wait timeout exceeded'")
        .unprepared()
        .await
        .expect_err("a lock timeout");
    let tried = Arc::new(AtomicUsize::new(0));
    let locks = Arc::clone(&tried);
    db::manager().before_executing(move |query| {
        if query.sql.to_lowercase().contains("for update") && locks.fetch_add(1, Ordering::SeqCst) < times {
            return Err(error.clone());
        }

        Ok(())
    });

    Ok(tried)
}

#[laravel::test]
async fn assigning_a_transaction_is_retried_up_to_five_times(app: Application) -> laravel::Result<()> {
    let owner = an_owner(&app).await?;
    let groceries = category(&owner, CategoryType::Expense).await?;
    let period = tracking(&owner, &[&groceries], &[]).await?;
    let transaction = spend(&owner, Some(&groceries), date(2026, 10, 13), -1_500).await?;
    let tried = lock_timeouts(4).await?;

    assign(&transaction).await?;

    assert_eq!(tried.load(Ordering::SeqCst), 5);
    assert_eq!(period_ids_of(&transaction).await?, [period.id]);
    assert_eq!(snapshot(&transaction, &period).await?, Some(1_500));

    Ok(())
}

#[laravel::test]
async fn a_batch_is_written_in_one_transaction_retried_up_to_five_times(app: Application) -> laravel::Result<()> {
    let owner = an_owner(&app).await?;
    let groceries = category(&owner, CategoryType::Expense).await?;
    let period = tracking(&owner, &[&groceries], &[]).await?;
    let mut transactions = Vec::new();
    for _ in 0..3 {
        transactions.push(spend(&owner, Some(&groceries), date(2026, 10, 13), -1_000).await?);
    }
    let tried = lock_timeouts(5).await?;

    let refused = BudgetTransactions::default()
        .assign_transactions(transactions.clone(), false)
        .await;
    assert!(refused.is_err());
    assert_eq!(tried.load(Ordering::SeqCst), 5);
    assert_eq!(BudgetTransaction::query().count().await?, 0);

    let queries = QueryLog::start();
    BudgetTransactions::default()
        .assign_transactions(transactions, false)
        .await?;
    let queries = queries.take();
    assert_eq!(tried.load(Ordering::SeqCst), 6);
    assert_eq!(
        starting_with(&queries, "insert into budget_transactions"),
        1,
        "{queries:#?}"
    );
    assert_eq!(period.budget_transactions().count().await?, 3);

    Ok(())
}

#[laravel::test]
async fn a_batch_reads_the_category_tree_once(app: Application) -> laravel::Result<()> {
    let owner = an_owner(&app).await?;
    let root = category(&owner, CategoryType::Expense).await?;
    let child = Category::factory().child_of(&root).create().await?;
    let grandchild = Category::factory().child_of(&child).create().await?;
    let period = tracking(&owner, &[&root], &[]).await?;
    let mut transactions = Vec::new();
    for _ in 0..5 {
        transactions.push(spend(&owner, Some(&grandchild), date(2026, 10, 13), -1_000).await?);
    }

    let queries = QueryLog::start();
    reassign(&transactions.iter().collect::<Vec<_>>()).await?;
    let queries = queries.take();

    assert_eq!(category_tree_reads(&queries), 1, "{queries:#?}");
    for transaction in &transactions {
        assert_eq!(period_ids_of(transaction).await?, [period.id]);
    }

    Ok(())
}

#[laravel::test]
async fn a_batch_reads_each_users_own_category_tree(app: Application) -> laravel::Result<()> {
    let mut periods = Vec::new();
    let mut transactions = Vec::new();
    for _ in 0..2 {
        let owner = an_owner(&app).await?;
        let root = category(&owner, CategoryType::Expense).await?;
        let child = Category::factory().child_of(&root).create().await?;
        periods.push(tracking(&owner, &[&root], &[]).await?);
        transactions.push(spend(&owner, Some(&child), date(2026, 10, 13), -1_000).await?);
    }

    let queries = QueryLog::start();
    reassign(&transactions.iter().collect::<Vec<_>>()).await?;
    let queries = queries.take();

    assert_eq!(category_tree_reads(&queries), 2, "{queries:#?}");
    assert_eq!(period_ids_of(&transactions[0]).await?, [periods[0].id]);
    assert_eq!(period_ids_of(&transactions[1]).await?, [periods[1].id]);

    Ok(())
}

#[laravel::test]
async fn a_batch_stops_the_category_walk_at_a_trashed_parent(app: Application) -> laravel::Result<()> {
    let owner = an_owner(&app).await?;
    let root = category(&owner, CategoryType::Expense).await?;
    let mut child = Category::factory().child_of(&root).create().await?;
    let grandchild = Category::factory().child_of(&child).create().await?;
    let period = tracking(&owner, &[&root], &[]).await?;
    let transaction = spend(&owner, Some(&grandchild), date(2026, 10, 13), -1_000).await?;
    assign(&transaction).await?;
    assert_eq!(period_ids_of(&transaction).await?, [period.id]);

    update!(child {
        deleted_at: Some(laravel::now().timestamp())
    })
    .await?;
    reassign(&[&transaction]).await?;

    assert_eq!(period_ids_of(&transaction).await?, Vec::<Uuid>::new());

    Ok(())
}

#[laravel::test]
async fn a_batch_sees_a_category_re_parented_since_the_previous_one(app: Application) -> laravel::Result<()> {
    let owner = an_owner(&app).await?;
    let (food, housing) = (
        category(&owner, CategoryType::Expense).await?,
        category(&owner, CategoryType::Expense).await?,
    );
    let groceries = Category::factory().child_of(&food).create().await?;
    let (food_period, housing_period) = (
        tracking(&owner, &[&food], &[]).await?,
        tracking(&owner, &[&housing], &[]).await?,
    );
    let transaction = spend(&owner, Some(&groceries), date(2026, 10, 13), -1_000).await?;
    let mut service = BudgetTransactions::default();

    service.assign_transactions(vec![transaction.clone()], false).await?;
    assert_eq!(period_ids_of(&transaction).await?, [food_period.id]);

    update!(Category::query().filter(Category::id.eq(groceries.id)) { parent_id: Some(housing.id) }).await?;
    service.assign_transactions(vec![transaction.clone()], false).await?;
    assert_eq!(period_ids_of(&transaction).await?, [housing_period.id]);

    Ok(())
}

#[laravel::test]
async fn a_backfill_writes_a_chunk_in_bulk(app: Application) -> laravel::Result<()> {
    let owner = an_owner(&app).await?;
    let groceries = category(&owner, CategoryType::Expense).await?;
    let mut transactions = Vec::new();
    for _ in 0..5 {
        transactions.push(spend(&owner, Some(&groceries), date(2026, 10, 13), -1_000).await?);
    }
    let period = tracking(&owner, &[&groceries], &[]).await?;

    let queries = QueryLog::start();
    let created = backfill(&period).await?;
    let queries = queries.take();

    let of_snapshots = queries.iter().filter(|sql| sql.contains("budget_transactions")).count();
    assert_eq!(of_snapshots, 2, "{queries:#?}");
    assert_eq!(created, 5);
    for transaction in &transactions {
        assert_eq!(snapshot(transaction, &period).await?, Some(1_000));
    }

    Ok(())
}

#[laravel::test]
async fn a_backfill_refreshes_stale_snapshots_and_only_counts_the_new_ones(app: Application) -> laravel::Result<()> {
    let owner = an_owner(&app).await?;
    let groceries = category(&owner, CategoryType::Expense).await?;
    let (stale, current, missing) = (
        spend(&owner, Some(&groceries), date(2026, 10, 13), -1_000).await?,
        spend(&owner, Some(&groceries), date(2026, 10, 13), -2_000).await?,
        spend(&owner, Some(&groceries), date(2026, 10, 13), -3_000).await?,
    );
    let period = tracking(&owner, &[&groceries], &[]).await?;
    app.travel_to("2026-10-08T12:00:00Z".parse::<Timestamp>()?);
    let last_week = Some(laravel::now().timestamp());
    let mut rows = Vec::new();
    for (transaction, amount) in [(&stale, 1_i64), (&current, 2_000)] {
        rows.push(
            create!(BudgetTransaction::factory() {
                transaction_id: transaction.id,
                budget_period_id: period.id,
                amount,
            })
            .await?,
        );
    }
    app.travel_to("2026-10-15T12:00:00Z".parse::<Timestamp>()?);
    let now = Some(laravel::now().timestamp());

    assert_eq!(backfill(&period).await?, 1);

    assert_eq!(period.budget_transactions().count().await?, 3);
    let refreshed = BudgetTransaction::find_or_fail(rows[0].id).await?;
    assert_eq!(
        (refreshed.amount, refreshed.created_at, refreshed.updated_at),
        (1_000, last_week, now)
    );
    let untouched = BudgetTransaction::find_or_fail(rows[1].id).await?;
    assert_eq!((untouched.amount, untouched.updated_at), (2_000, last_week));
    let new = BudgetTransaction::query()
        .filter(BudgetTransaction::transaction_id.eq(missing.id))
        .sole()
        .await?;
    assert_eq!((new.amount, new.created_at), (3_000, now));

    Ok(())
}

#[laravel::test]
async fn a_batch_reads_the_budget_periods_once_per_user(app: Application) -> laravel::Result<()> {
    let owner = an_owner(&app).await?;
    let groceries = category(&owner, CategoryType::Expense).await?;
    let trip = label(&owner).await?;
    tracking(&owner, &[&groceries], &[]).await?;
    catch_all(&owner).await?;

    for size in [3, 15] {
        let mut transactions = Vec::new();
        for _ in 0..size {
            let transaction = spend(&owner, Some(&groceries), date(2026, 10, 13), -1_000).await?;
            transaction.attach_labels([trip.id]).await?;
            transactions.push(transaction);
        }

        let queries = QueryLog::start();
        reassign(&transactions.iter().collect::<Vec<_>>()).await?;
        let queries = queries.take();

        let reads = queries
            .iter()
            .filter(|sql| sql.starts_with("select") && sql.contains("from `budget_periods`"))
            .count();
        assert_eq!(reads, 1, "{size} transactions: {queries:#?}");
    }

    Ok(())
}

#[laravel::test]
async fn a_mixed_batch_lands_every_transaction_where_assigning_it_alone_would(app: Application) -> laravel::Result<()> {
    let owner = an_owner(&app).await?;
    let parent = category(&owner, CategoryType::Expense).await?;
    let child = create!(Category::factory().child_of(&parent) { r#type: CategoryType::Expense }).await?;
    let untracked = category(&owner, CategoryType::Expense).await?;
    let trip = label(&owner).await?;
    let by_category = tracking(&owner, &[&parent], &[]).await?;
    let by_label = tracking(&owner, &[], &[&trip]).await?;
    let archived = tracking(&owner, &[&parent], &[]).await?;
    update!(Budget::query().filter(Budget::id.eq(archived.budget_id)) {
        archived_at: Some("2026-10-10T12:00:00Z".parse::<Timestamp>()?)
    })
    .await?;
    let absorbing = catch_all(&owner).await?;
    let deleted = tracking(&owner, &[&parent], &[]).await?;
    update!(Budget::query().filter(Budget::id.eq(deleted.budget_id)) {
        deleted_at: Some(laravel::now().timestamp())
    })
    .await?;

    let other = an_owner(&app).await?;
    let other_category = category(&other, CategoryType::Expense).await?;
    let other_label = label(&other).await?;
    let other_budget = create!(Budget::factory() { user_id: other.user.id }).await?;
    other_budget.labels().attach(other_label.id).await?;
    let ends_today = create!(BudgetPeriod::factory() {
        budget_id: other_budget.id,
        start_date: date(2026, 10, 5),
        end_date: TODAY,
    })
    .await?;

    let cases = [
        // Before the archive day both budgets on the parent count it; from it on, only one.
        (
            &owner,
            &child,
            date(2026, 10, 5),
            None,
            vec![by_category.id, archived.id],
        ),
        (&owner, &child, date(2026, 10, 10), None, vec![by_category.id]),
        (&owner, &child, date(2026, 10, 13), None, vec![by_category.id]),
        // By category and by label at once.
        (
            &owner,
            &parent,
            date(2026, 10, 13),
            Some(&trip),
            vec![by_category.id, by_label.id],
        ),
        // A label claim keeps it out of the catch-all, which takes what nothing claims.
        (&owner, &untracked, date(2026, 10, 13), Some(&trip), vec![by_label.id]),
        (&owner, &untracked, date(2026, 10, 13), None, vec![absorbing.id]),
        // Outside every period.
        (&owner, &child, date(2026, 8, 16), None, vec![]),
        // The other user's label, on its period's last and first days and the day before.
        (&other, &other_category, TODAY, Some(&other_label), vec![ends_today.id]),
        (
            &other,
            &other_category,
            date(2026, 10, 5),
            Some(&other_label),
            vec![ends_today.id],
        ),
        (&other, &other_category, date(2026, 10, 4), Some(&other_label), vec![]),
        (&other, &other_category, date(2026, 10, 13), None, vec![]),
    ];
    let mut expected = Vec::new();
    for (owner, category, day, label, mut period_ids) in cases {
        let transaction = spend(owner, Some(category), day, -1_000).await?;
        if let Some(label) = label {
            transaction.attach_labels([label.id]).await?;
        }
        period_ids.sort_unstable();
        expected.push((transaction, period_ids));
    }

    for (transaction, period_ids) in &expected {
        BudgetTransactions::default()
            .assign_transaction(transaction.clone(), false)
            .await?;
        assert_eq!(
            &sorted_period_ids_of(transaction).await?,
            period_ids,
            "alone, on {}",
            transaction.transaction_date
        );
    }
    BudgetTransaction::query().delete().await?;
    reassign(&expected.iter().map(|(transaction, _)| transaction).collect::<Vec<_>>()).await?;
    for (transaction, period_ids) in &expected {
        assert_eq!(
            &sorted_period_ids_of(transaction).await?,
            period_ids,
            "in a batch, on {}",
            transaction.transaction_date
        );
    }

    Ok(())
}

#[laravel::test]
async fn a_batch_locks_and_cleans_up_in_a_fixed_number_of_queries(app: Application) -> laravel::Result<()> {
    let owner = an_owner(&app).await?;
    let tracked = category(&owner, CategoryType::Expense).await?;
    let untracked = category(&owner, CategoryType::Income).await?;
    let elsewhere = category(&owner, CategoryType::Expense).await?;
    let period = tracking(&owner, &[&tracked], &[]).await?;
    let stale = tracking(&owner, &[&elsewhere], &[]).await?;

    for size in [4, 16] {
        let mut transactions = Vec::new();
        for index in 0..size {
            let category = if index % 2 == 1 { &tracked } else { &untracked };
            let transaction = spend(&owner, Some(category), date(2026, 10, 13), -1_000).await?;
            create!(BudgetTransaction::factory() { transaction_id: transaction.id, budget_period_id: stale.id })
                .await?;
            if index % 4 == 1 {
                create!(BudgetTransaction::factory() { transaction_id: transaction.id, budget_period_id: period.id })
                    .await?;
            }
            transactions.push(transaction);
        }

        let queries = QueryLog::start();
        reassign(&transactions.iter().collect::<Vec<_>>()).await?;
        let queries = queries.take();

        let locks = queries
            .iter()
            .filter(|sql| sql.to_lowercase().contains("for update"))
            .count();
        // One delete for those matching nothing, one for those matching the period.
        assert_eq!(
            (
                locks,
                starting_with(&queries, "delete from budget_transactions"),
                starting_with(&queries, "insert into budget_transactions"),
            ),
            (1, 2, 1),
            "{size} transactions: {queries:#?}"
        );
    }

    Ok(())
}

#[laravel::test]
async fn a_batch_drops_stale_snapshots_keeps_current_ones_and_refreshes_their_amounts(
    app: Application,
) -> laravel::Result<()> {
    let owner = an_owner(&app).await?;
    let (tracked, other) = (
        category(&owner, CategoryType::Expense).await?,
        category(&owner, CategoryType::Expense).await?,
    );
    let (period, stale) = (
        tracking(&owner, &[&tracked], &[]).await?,
        tracking(&owner, &[&other], &[]).await?,
    );
    let day = date(2026, 10, 13);
    let (moved, changed, unchanged, orphaned) = (
        spend(&owner, Some(&tracked), day, -1_000).await?,
        spend(&owner, Some(&tracked), day, -2_500).await?,
        spend(&owner, Some(&tracked), day, -3_000).await?,
        spend(&owner, None, day, -4_000).await?,
    );
    app.travel_to("2026-10-14T12:00:00Z".parse::<Timestamp>()?);
    let yesterday = Some(laravel::now().timestamp());
    for (transaction, period, amount) in [
        (&moved, &stale, 1_000_i64),
        (&changed, &period, 2_000),
        (&unchanged, &period, 3_000),
        (&orphaned, &period, 4_000),
        (&orphaned, &stale, 4_000),
    ] {
        create!(BudgetTransaction::factory() {
            transaction_id: transaction.id,
            budget_period_id: period.id,
            amount,
        })
        .await?;
    }
    app.travel_to("2026-10-15T12:00:00Z".parse::<Timestamp>()?);

    BudgetTransactions::default()
        .assign_transactions(
            vec![moved.clone(), changed.clone(), unchanged.clone(), orphaned.clone()],
            false,
        )
        .await?;

    for (transaction, amount) in [(&moved, 1_000), (&changed, 2_500), (&unchanged, 3_000)] {
        assert_eq!(period_ids_of(transaction).await?, [period.id]);
        assert_eq!(snapshot(transaction, &period).await?, Some(amount));
    }
    let untouched = BudgetTransaction::query()
        .filter(BudgetTransaction::transaction_id.eq(unchanged.id))
        .sole()
        .await?;
    assert_eq!(untouched.updated_at, yesterday);
    assert_eq!(period_ids_of(&orphaned).await?, Vec::<Uuid>::new());

    Ok(())
}

/// A period like [`tracking`]'s whose budget emails about each new transaction.
async fn announcing(owner: &Owner, category: &Category) -> laravel::Result<BudgetPeriod> {
    let period = tracking(owner, &[category], &[]).await?;
    update!(Budget::query().filter(Budget::id.eq(period.budget_id)) { notify_on_new_transaction: true }).await?;
    update!(BudgetPeriod::query().filter(BudgetPeriod::id.eq(period.id)) { allocated_amount: 1_000_000_i64 }).await?;

    Ok(period)
}

/// The transaction and the period of each budget email queued, sorted.
fn announced(mail: &mail::MailFake) -> Vec<(Uuid, Uuid)> {
    let mut announced: Vec<(Uuid, Uuid)> = mail
        .queued::<BudgetNotificationEmail>()
        .iter()
        .map(|queued| {
            let email = queued.mailable();
            (email.transaction.as_ref().expect("a transaction").id, email.period.id)
        })
        .collect();
    announced.sort_unstable();

    announced
}

/// PHP swaps the notification service for one that records its calls. Here the emails tell which
/// periods were passed as newly joined, and the limit flags it clears which ones as matching.
#[laravel::test]
async fn a_batch_announces_the_periods_each_transaction_newly_joined(app: Application) -> laravel::Result<()> {
    let owner = an_owner(&app).await?;
    let groceries = category(&owner, CategoryType::Expense).await?;
    let (first, second) = (
        announcing(&owner, &groceries).await?,
        announcing(&owner, &groceries).await?,
    );
    let day = date(2026, 10, 13);
    let (fresh, half_assigned) = (
        spend(&owner, Some(&groceries), day, -1_000).await?,
        spend(&owner, Some(&groceries), day, -1_000).await?,
    );
    create!(BudgetTransaction::factory() { transaction_id: half_assigned.id, budget_period_id: first.id }).await?;
    // PHP's transaction has no user at all, which the column doesn't allow. One whose owner was deleted
    // is the nearest: Rust skips it on purpose, where PHP would fail the batch on it.
    let mut gone = an_owner(&app).await?;
    let theirs = category(&gone, CategoryType::Expense).await?;
    announcing(&gone, &theirs).await?;
    let unowned = spend(&gone, Some(&theirs), day, -1_000).await?;
    update!(gone.user {
        deleted_at: Some(laravel::now().timestamp())
    })
    .await?;

    let mail = mail::fake();
    BudgetTransactions::default()
        .assign_transactions(vec![fresh.clone(), half_assigned.clone(), unowned.clone()], true)
        .await?;

    let mut expected = vec![
        (fresh.id, first.id),
        (fresh.id, second.id),
        (half_assigned.id, second.id),
    ];
    expected.sort_unstable();
    assert_eq!(announced(&mail), expected);
    assert_eq!(period_ids_of(&unowned).await?, Vec::<Uuid>::new());

    update!(BudgetPeriod::query() { close_to_limit_notified: true }).await?;
    BudgetTransactions::default()
        .assign_transactions(vec![half_assigned], true)
        .await?;
    let still_flagged = BudgetPeriod::query()
        .filter(BudgetPeriod::id.is_in([first.id, second.id]))
        .filter(BudgetPeriod::close_to_limit_notified.eq(true))
        .count()
        .await?;
    assert_eq!(still_flagged, 0, "both periods still match");
    assert_eq!(announced(&mail).len(), 3, "neither is new any more");

    Ok(())
}

#[laravel::test]
async fn a_batch_without_notifying_sends_nothing(app: Application) -> laravel::Result<()> {
    let owner = an_owner(&app).await?;
    let groceries = category(&owner, CategoryType::Expense).await?;
    let period = announcing(&owner, &groceries).await?;
    let transaction = spend(&owner, Some(&groceries), date(2026, 10, 13), -1_000).await?;
    let mail = mail::fake();

    BudgetTransactions::default()
        .assign_transactions(vec![transaction.clone()], false)
        .await?;

    assert_eq!(announced(&mail), []);
    assert_eq!(period_ids_of(&transaction).await?, [period.id]);

    Ok(())
}

#[laravel::test]
async fn a_notification_failing_for_one_transaction_lets_the_others_go_out(app: Application) -> laravel::Result<()> {
    let owner = an_owner(&app).await?;
    let groceries = category(&owner, CategoryType::Expense).await?;
    let period = announcing(&owner, &groceries).await?;
    let day = date(2026, 10, 13);
    // The batch notifies in ID order, and IDs made in the same millisecond sort at random.
    let mut pair = [
        spend(&owner, Some(&groceries), day, -1_000).await?,
        spend(&owner, Some(&groceries), day, -1_000).await?,
    ];
    pair.sort_by_key(|transaction| transaction.id);
    let [failing, other] = pair;
    // The first email to be sent asks whether its address is suppressed, and finds the server down.
    let asked = AtomicUsize::new(0);
    db::manager().before_executing(move |query| {
        if query.sql.contains("suppressed_email_addresses") && asked.fetch_add(1, Ordering::SeqCst) == 0 {
            return Err(laravel::Error::msg("Mail server down"));
        }

        Ok(())
    });
    let mail = mail::fake();
    let logs = Logs::capture();

    BudgetTransactions::default()
        .assign_transactions(vec![failing.clone(), other.clone()], true)
        .await?;

    assert_eq!(announced(&mail), [(other.id, period.id)]);
    assert_eq!(period_ids_of(&failing).await?, [period.id]);
    assert_eq!(period_ids_of(&other).await?, [period.id]);
    let reported = logs.reported();
    assert_eq!(reported.len(), 1, "{reported:?}");
    assert!(format!("{reported:?}").contains("Mail server down"), "{reported:?}");

    Ok(())
}
