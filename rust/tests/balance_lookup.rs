//! Looking up an account's balance on a day.

use app::enums::AccountType;
use app::models::{Account, AccountBalance, Label, Transaction, User};
use app::services::balance_lookup::BalanceLookup;
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::time::civil::{Date, date};

use crate::support::QueryLog;

async fn checking_account() -> laravel::Result<(User, Account)> {
    let user = User::factory().create().await?;
    let account = create!(Account::factory() {
        user_id: user.id,
        r#type: AccountType::Checking,
        currency_code: "USD",
    })
    .await?;

    Ok((user, account))
}

async fn balance(account: &Account, day: Date, balance: i64, invested_amount: Option<i64>) -> laravel::Result<()> {
    create!(AccountBalance::factory() {
        account_id: account.id,
        balance_date: day,
        balance,
        invested_amount,
    })
    .await?;

    Ok(())
}

async fn movement(user: &User, account: &Account, day: Date, amount: i64) -> laravel::Result<Transaction> {
    create!(Transaction::factory() {
        user_id: user.id,
        account_id: account.id,
        transaction_date: day,
        amount,
    })
    .await
}

async fn lookup(accounts: &[&Account], start: Date, end: Date) -> laravel::Result<BalanceLookup> {
    let ids: Vec<_> = accounts.iter().map(|account| account.id).collect();

    BalanceLookup::for_accounts(&ids, start, end).await
}

#[laravel::test]
async fn balance_lookup_carries_a_balance_from_before_the_range(_app: Application) -> laravel::Result<()> {
    let (_, account) = checking_account().await?;
    balance(&account, date(2025, 12, 15), 100_000, None).await?;

    let lookup = lookup(&[&account], date(2026, 1, 1), date(2026, 1, 31)).await?;

    assert_eq!(lookup.balance_at(account.id, date(2026, 1, 15)), 100_000);
    assert_eq!(lookup.balance_at(account.id, date(2026, 1, 31)), 100_000);

    Ok(())
}

#[laravel::test]
async fn balance_lookup_reads_zero_without_a_balance(_app: Application) -> laravel::Result<()> {
    let (_, account) = checking_account().await?;

    let lookup = lookup(&[&account], date(2026, 1, 1), date(2026, 1, 31)).await?;

    assert_eq!(lookup.balance_at(account.id, date(2026, 1, 15)), 0);

    Ok(())
}

#[laravel::test]
async fn balance_lookup_reads_the_latest_balance_on_or_before_the_day(_app: Application) -> laravel::Result<()> {
    let (_, account) = checking_account().await?;
    balance(&account, date(2026, 1, 5), 100_000, None).await?;
    balance(&account, date(2026, 1, 20), 200_000, None).await?;

    let lookup = lookup(&[&account], date(2026, 1, 1), date(2026, 1, 31)).await?;

    assert_eq!(lookup.balance_at(account.id, date(2026, 1, 3)), 0);
    assert_eq!(lookup.balance_at(account.id, date(2026, 1, 5)), 100_000);
    assert_eq!(lookup.balance_at(account.id, date(2026, 1, 15)), 100_000);
    assert_eq!(lookup.balance_at(account.id, date(2026, 1, 20)), 200_000);
    assert_eq!(lookup.balance_at(account.id, date(2026, 1, 31)), 200_000);

    Ok(())
}

#[laravel::test]
async fn balance_lookup_with_no_accounts_reads_nothing(_app: Application) -> laravel::Result<()> {
    let lookup = lookup(&[], date(2026, 1, 1), date(2026, 1, 31)).await?;
    let unknown = laravel::str::Uuid::max();

    assert_eq!(lookup.balance_at(unknown, date(2026, 1, 15)), 0);
    assert_eq!(lookup.invested_amount_at(unknown, date(2026, 1, 15)), None);

    Ok(())
}

#[laravel::test]
async fn balance_lookup_seeds_the_invested_amount_with_the_latest_one_before_the_range(
    _app: Application,
) -> laravel::Result<()> {
    let (_, account) = checking_account().await?;
    balance(&account, date(2025, 12, 1), 400_000, Some(300_000)).await?;
    balance(&account, date(2025, 12, 20), 450_000, None).await?;
    let other = create!(Account::factory() { r#type: AccountType::Investment }).await?;
    balance(&other, date(2026, 1, 5), 500_000, Some(400_000)).await?;
    balance(&other, date(2026, 1, 20), 550_000, None).await?;

    let lookup = lookup(&[&account, &other], date(2026, 1, 1), date(2026, 1, 31)).await?;

    assert_eq!(lookup.balance_at(account.id, date(2026, 1, 10)), 450_000);
    assert_eq!(lookup.invested_amount_at(account.id, date(2026, 1, 10)), Some(300_000));
    assert_eq!(lookup.invested_amount_at(other.id, date(2026, 1, 25)), Some(400_000));

    Ok(())
}

/// A bank connected today: one balance, and the movements behind it.
#[laravel::test]
async fn balance_lookup_walks_a_later_balance_back_through_the_movements(_app: Application) -> laravel::Result<()> {
    let (user, account) = checking_account().await?;
    balance(&account, date(2026, 3, 31), 100_000, None).await?;
    movement(&user, &account, date(2026, 2, 10), -30_000).await?;
    movement(&user, &account, date(2026, 3, 10), 50_000).await?;

    let lookup = lookup(&[&account], date(2026, 1, 1), date(2026, 3, 31)).await?;

    assert_eq!(lookup.balance_at(account.id, date(2026, 1, 31)), 80_000);
    assert_eq!(lookup.balance_at(account.id, date(2026, 2, 28)), 50_000);
    assert_eq!(lookup.balance_at(account.id, date(2026, 3, 31)), 100_000);

    Ok(())
}

#[laravel::test]
async fn balance_lookup_never_walks_a_balance_forward(_app: Application) -> laravel::Result<()> {
    let (user, account) = checking_account().await?;
    balance(&account, date(2025, 12, 31), 100_000, None).await?;
    movement(&user, &account, date(2026, 1, 10), -25_000).await?;
    let same_day = create!(Account::factory() { user_id: user.id }).await?;
    balance(&same_day, date(2026, 1, 31), 100_000, None).await?;
    movement(&user, &same_day, date(2026, 1, 31), -40_000).await?;

    let lookup = lookup(&[&account, &same_day], date(2026, 1, 1), date(2026, 1, 31)).await?;

    assert_eq!(lookup.balance_at(account.id, date(2026, 1, 5)), 100_000);
    assert_eq!(lookup.balance_at(account.id, date(2026, 1, 31)), 100_000);
    assert_eq!(lookup.balance_at(same_day.id, date(2026, 1, 31)), 100_000);

    Ok(())
}

#[laravel::test]
async fn balance_lookup_stays_silent_without_movements_to_walk_back(_app: Application) -> laravel::Result<()> {
    let (user, account) = checking_account().await?;
    balance(&account, date(2026, 3, 15), 100_000, None).await?;
    movement(&user, &account, date(2026, 4, 10), -20_000).await?;
    let mut deleted = movement(&user, &account, date(2026, 1, 10), -20_000).await?;
    update!(deleted {
        deleted_at: laravel::now().timestamp()
    })
    .await?;

    let lookup = lookup(&[&account], date(2026, 2, 1), date(2026, 3, 31)).await?;

    assert_eq!(lookup.balance_at(account.id, date(2026, 2, 28)), 0);
    assert_eq!(lookup.balance_at(account.id, date(2026, 3, 31)), 100_000);

    Ok(())
}

#[laravel::test]
async fn balance_lookup_repeats_a_later_balance_for_an_account_that_moved_before_the_range(
    _app: Application,
) -> laravel::Result<()> {
    let (user, account) = checking_account().await?;
    balance(&account, date(2026, 3, 15), 100_000, None).await?;
    movement(&user, &account, date(2026, 1, 10), -20_000).await?;

    let lookup = lookup(&[&account], date(2026, 2, 1), date(2026, 3, 31)).await?;

    assert_eq!(lookup.balance_at(account.id, date(2026, 2, 28)), 100_000);
    assert_eq!(lookup.balance_at(account.id, date(2026, 3, 31)), 100_000);

    Ok(())
}

#[laravel::test]
#[should_panic(expected = "can be walked back")]
async fn balance_lookup_refuses_to_walk_back_past_the_range_start(_app: Application) {
    let (user, account) = checking_account().await.unwrap();
    balance(&account, date(2026, 3, 15), 100_000, None).await.unwrap();
    movement(&user, &account, date(2026, 1, 10), -20_000).await.unwrap();

    let lookup = lookup(&[&account], date(2026, 2, 1), date(2026, 3, 31)).await.unwrap();

    let _ = lookup.balance_at(account.id, date(2026, 1, 31));
}

/// 330 is the owner's share; each day's movements scale on their own, to 3, 3 and 0.
#[laravel::test]
async fn balance_lookup_walks_a_shared_account_back_through_its_scaled_days(_app: Application) -> laravel::Result<()> {
    let (user, mut account) = checking_account().await?;
    update!(account {
        ownership_applies_to_balance: true,
        ownership_percentage: 33_i8,
    })
    .await?;
    balance(&account, date(2026, 3, 31), 1000, None).await?;
    movement(&user, &account, date(2026, 2, 10), 10).await?;
    movement(&user, &account, date(2026, 2, 20), 10).await?;
    movement(&user, &account, date(2026, 3, 10), -1).await?;

    let lookup = lookup(&[&account], date(2026, 1, 1), date(2026, 3, 31)).await?;

    assert_eq!(lookup.balance_at(account.id, date(2026, 1, 31)), 324);
    assert_eq!(lookup.balance_at(account.id, date(2026, 2, 10)), 327);
    assert_eq!(lookup.balance_at(account.id, date(2026, 2, 20)), 330);
    assert_eq!(lookup.balance_at(account.id, date(2026, 3, 31)), 330);

    Ok(())
}

#[laravel::test]
async fn balance_lookup_scales_a_shared_accounts_invested_amount(_app: Application) -> laravel::Result<()> {
    let (_, mut account) = checking_account().await?;
    update!(account {
        ownership_applies_to_balance: true,
        ownership_percentage: 50_i8,
    })
    .await?;
    balance(&account, date(2026, 1, 5), 5000, Some(1001)).await?;
    balance(&account, date(2026, 1, 10), 5000, None).await?;
    balance(&account, date(2026, 1, 20), 5000, Some(3000)).await?;

    let lookup = lookup(&[&account], date(2026, 1, 1), date(2026, 1, 31)).await?;

    assert_eq!(lookup.invested_amount_at(account.id, date(2026, 1, 4)), None);
    assert_eq!(lookup.invested_amount_at(account.id, date(2026, 1, 12)), Some(501));
    assert_eq!(lookup.invested_amount_at(account.id, date(2026, 1, 25)), Some(1500));
    assert_eq!(lookup.balance_at(account.id, date(2026, 1, 12)), 2500);

    Ok(())
}

#[laravel::test]
async fn balance_lookup_leaves_onboarding_estimates_out_of_the_walk_back(_app: Application) -> laravel::Result<()> {
    let (user, account) = checking_account().await?;
    let estimate = Label::factory().estimate().for_(Label::user, &user).create().await?;
    balance(&account, date(2026, 3, 31), 250_000, None).await?;
    movement(&user, &account, date(2026, 3, 10), -10_000).await?;
    movement(&user, &account, date(2026, 2, 1), -169_500)
        .await?
        .attach_labels([estimate.id])
        .await?;

    let lookup = lookup(&[&account], date(2026, 1, 1), date(2026, 3, 31)).await?;

    assert_eq!(lookup.balance_at(account.id, date(2026, 1, 31)), 260_000);
    assert_eq!(lookup.balance_at(account.id, date(2026, 2, 28)), 260_000);
    assert_eq!(lookup.balance_at(account.id, date(2026, 3, 31)), 250_000);

    Ok(())
}

#[laravel::test]
async fn balance_lookup_history_starts_at_the_first_movement_or_balance(_app: Application) -> laravel::Result<()> {
    let (user, account) = checking_account().await?;
    balance(&account, date(2026, 3, 31), 100_000, None).await?;
    movement(&user, &account, date(2026, 2, 15), -10_000).await?;
    let first_balance = create!(Account::factory() { user_id: user.id }).await?;
    balance(&first_balance, date(2026, 2, 10), 100_000, None).await?;
    movement(&user, &first_balance, date(2026, 3, 15), -10_000).await?;

    let mut lookup = lookup(&[&account, &first_balance], date(2026, 1, 1), date(2026, 3, 31)).await?;

    assert!(!lookup.has_history_on(account.id, date(2026, 2, 14)).await?);
    assert!(lookup.has_history_on(account.id, date(2026, 2, 15)).await?);
    assert!(!lookup.has_history_on(first_balance.id, date(2026, 1, 31)).await?);
    assert!(lookup.has_history_on(first_balance.id, date(2026, 2, 10)).await?);

    Ok(())
}

#[laravel::test]
async fn balance_lookup_history_covers_the_range_for_an_account_known_before_it(
    _app: Application,
) -> laravel::Result<()> {
    let (user, account) = checking_account().await?;
    balance(&account, date(2026, 3, 31), 100_000, None).await?;
    movement(&user, &account, date(2025, 11, 20), -10_000).await?;
    movement(&user, &account, date(2026, 3, 10), -10_000).await?;
    let seeded = create!(Account::factory() { user_id: user.id }).await?;
    balance(&seeded, date(2025, 12, 15), 100_000, None).await?;
    let empty = create!(Account::factory() { user_id: user.id }).await?;

    let mut lookup = lookup(&[&account, &seeded, &empty], date(2026, 1, 1), date(2026, 3, 31)).await?;

    assert!(lookup.has_history_on(account.id, date(2026, 1, 31)).await?);
    assert!(lookup.has_history_on(seeded.id, date(2026, 1, 31)).await?);
    assert!(!lookup.has_history_on(empty.id, date(2026, 1, 31)).await?);
    assert_eq!(lookup.balance_at(empty.id, date(2026, 1, 31)), 0);

    Ok(())
}

#[laravel::test]
async fn balance_lookup_answers_for_each_of_several_accounts(_app: Application) -> laravel::Result<()> {
    let (user, account) = checking_account().await?;
    let savings = create!(Account::factory() { user_id: user.id, r#type: AccountType::Savings }).await?;
    balance(&account, date(2026, 1, 10), 100_000, None).await?;
    balance(&savings, date(2026, 1, 10), 500_000, None).await?;

    let lookup = lookup(&[&account, &savings], date(2026, 1, 1), date(2026, 1, 31)).await?;

    assert_eq!(lookup.balance_at(account.id, date(2026, 1, 15)), 100_000);
    assert_eq!(lookup.balance_at(savings.id, date(2026, 1, 15)), 500_000);
    assert_eq!(lookup.invested_amount_at(account.id, date(2026, 1, 15)), None);

    Ok(())
}

#[laravel::test]
async fn balance_lookup_prefers_a_recorded_balance_to_a_walk_back(_app: Application) -> laravel::Result<()> {
    let (user, account) = checking_account().await?;
    balance(&account, date(2026, 1, 5), 100_000, None).await?;
    balance(&account, date(2026, 1, 20), 200_000, None).await?;
    movement(&user, &account, date(2026, 1, 10), 100_000).await?;

    let lookup = lookup(&[&account], date(2026, 1, 1), date(2026, 1, 31)).await?;

    assert_eq!(lookup.balance_at(account.id, date(2026, 1, 15)), 100_000);

    Ok(())
}

#[laravel::test]
async fn balance_lookup_repeats_the_balance_over_a_quiet_stretch(_app: Application) -> laravel::Result<()> {
    let (user, account) = checking_account().await?;
    balance(&account, date(2026, 3, 15), 100_000, None).await?;
    movement(&user, &account, date(2026, 1, 10), -20_000).await?;

    let lookup = lookup(&[&account], date(2025, 12, 1), date(2026, 3, 31)).await?;

    assert_eq!(lookup.balance_at(account.id, date(2026, 2, 28)), 100_000);
    assert_eq!(lookup.balance_at(account.id, date(2026, 1, 5)), 120_000);

    Ok(())
}

/// The queries on `transactions` in the log.
fn transaction_queries(queries: &QueryLog) -> Vec<String> {
    let mut queries = queries.take();
    queries.retain(|sql| sql.contains("`transactions`"));

    queries
}

/// A balance from before the range answers for every day in it.
#[laravel::test]
async fn balance_lookup_never_reads_the_movements_of_an_account_seeded_before_the_range(
    _app: Application,
) -> laravel::Result<()> {
    let (user, account) = checking_account().await?;
    balance(&account, date(2026, 1, 20), 100_000, None).await?;
    balance(&account, date(2026, 3, 15), 160_000, None).await?;
    movement(&user, &account, date(2026, 1, 10), -30_000).await?;
    movement(&user, &account, date(2026, 2, 10), 60_000).await?;
    let queries = QueryLog::start();

    let lookup = lookup(&[&account], date(2026, 2, 1), date(2026, 3, 31)).await?;

    assert!(transaction_queries(&queries).is_empty());
    for (day, expected) in [
        (date(2026, 2, 1), 100_000),
        (date(2026, 2, 28), 100_000),
        (date(2026, 3, 15), 160_000),
        (date(2026, 3, 31), 160_000),
    ] {
        assert_eq!(lookup.balance_at(account.id, day), expected, "{day}");
    }

    Ok(())
}

/// Only the range's movements are read, and only those of the account that needs a walk back.
#[laravel::test]
async fn balance_lookup_reads_only_the_movements_it_walks_back_through(_app: Application) -> laravel::Result<()> {
    let (user, seeded) = checking_account().await?;
    let connected = create!(Account::factory() { user_id: user.id, r#type: AccountType::Savings }).await?;
    balance(&seeded, date(2026, 1, 31), 300_000, None).await?;
    movement(&user, &seeded, date(2026, 2, 15), -50_000).await?;
    balance(&connected, date(2026, 3, 31), 100_000, None).await?;
    for (day, amount) in [
        (date(2025, 11, 20), -70_000),
        (date(2026, 2, 1), -10_000),
        (date(2026, 3, 10), 50_000),
        (date(2026, 4, 5), 99_000),
    ] {
        movement(&user, &connected, day, amount).await?;
    }
    let queries = QueryLog::start();

    let lookup = lookup(&[&seeded, &connected], date(2026, 2, 1), date(2026, 3, 31)).await?;

    let queries = transaction_queries(&queries);
    let [sql] = &queries[..] else {
        panic!("one query: {queries:?}");
    };
    for condition in [
        "`account_id` in (?)",
        "`transaction_date` >= ?",
        "`transaction_date` <= ?",
    ] {
        assert!(sql.contains(condition), "{condition} in {sql}");
    }

    assert_eq!(lookup.balance_at(seeded.id, date(2026, 2, 28)), 300_000);
    assert_eq!(lookup.balance_at(seeded.id, date(2026, 3, 31)), 300_000);
    assert_eq!(lookup.balance_at(connected.id, date(2026, 2, 1)), 50_000);
    assert_eq!(lookup.balance_at(connected.id, date(2026, 2, 28)), 50_000);
    assert_eq!(lookup.balance_at(connected.id, date(2026, 3, 10)), 100_000);
    assert_eq!(lookup.balance_at(connected.id, date(2026, 3, 31)), 100_000);

    Ok(())
}

#[laravel::test]
async fn balance_lookup_has_no_movements_to_walk_back_with_only_estimates(_app: Application) -> laravel::Result<()> {
    let (user, account) = checking_account().await?;
    let estimate = Label::factory().estimate().for_(Label::user, &user).create().await?;
    balance(&account, date(2026, 3, 31), 250_000, None).await?;
    movement(&user, &account, date(2025, 12, 1), -169_500)
        .await?
        .attach_labels([estimate.id])
        .await?;

    let mut lookup = lookup(&[&account], date(2026, 1, 1), date(2026, 3, 31)).await?;

    assert_eq!(lookup.balance_at(account.id, date(2026, 2, 28)), 0);
    assert!(!lookup.has_history_on(account.id, date(2026, 2, 28)).await?);
    assert!(lookup.has_history_on(account.id, date(2026, 3, 31)).await?);

    Ok(())
}

/// A lookup for a monthly chart reads fewer balances, and has to answer as one that reads them all.
#[laravel::test]
async fn balance_lookup_for_month_ends_answers_as_one_for_every_day(_app: Application) -> laravel::Result<()> {
    let (user, seeded) = checking_account().await?;
    let investment = |share: i8| {
        create!(Account::factory() {
            user_id: user.id,
            r#type: AccountType::Investment,
            ownership_applies_to_balance: share < 100,
            ownership_percentage: share,
        })
    };
    let connected = create!(Account::factory() { user_id: user.id, r#type: AccountType::Savings }).await?;
    let quiet = create!(Account::factory() { user_id: user.id, r#type: AccountType::Savings }).await?;
    let empty = create!(Account::factory() { user_id: user.id, r#type: AccountType::Savings }).await?;
    let (gaps, shared, never) = (investment(100).await?, investment(33).await?, investment(100).await?);
    for (account, day, amount, invested) in [
        (&seeded, date(2025, 11, 3), 10_000, None),
        (&seeded, date(2026, 2, 27), 20_000, None),
        (&seeded, date(2026, 2, 28), 21_000, None),
        (&seeded, date(2026, 4, 14), 30_000, None),
        // After today, in its month.
        (&seeded, date(2026, 4, 20), 31_000, None),
        (&connected, date(2026, 3, 5), 40_000, None),
        (&connected, date(2026, 3, 20), 45_000, None),
        (&quiet, date(2026, 2, 10), 50_000, None),
        (&quiet, date(2026, 2, 12), 51_000, None),
        // The invested amount is older than each month's closing balance, and than the seed.
        (&gaps, date(2025, 10, 1), 60_000, Some(55_000)),
        (&gaps, date(2025, 12, 1), 61_000, None),
        (&gaps, date(2026, 2, 3), 62_000, Some(56_000)),
        (&gaps, date(2026, 2, 20), 63_000, None),
        (&gaps, date(2026, 4, 10), 64_000, Some(57_000)),
        (&gaps, date(2026, 4, 15), 65_000, None),
        (&gaps, date(2026, 4, 25), 66_000, Some(58_000)),
        (&shared, date(2026, 1, 15), 1_000, Some(999)),
        (&shared, date(2026, 3, 31), 2_000, Some(1_001)),
        (&never, date(2025, 12, 31), 70_000, None),
        (&never, date(2026, 3, 1), 71_000, None),
    ] {
        balance(account, day, amount, invested).await?;
    }
    movement(&user, &connected, date(2026, 1, 20), -5_000).await?;
    movement(&user, &connected, date(2026, 3, 10), 7_000).await?;
    movement(&user, &shared, date(2025, 12, 20), 500).await?;

    let accounts = [seeded, connected, quiet, empty, gaps, shared, never];
    let (start, end, today) = (date(2026, 1, 1), date(2026, 4, 30), date(2026, 4, 15));
    let mut daily = lookup(&accounts.iter().collect::<Vec<_>>(), start, end).await?;
    let mut monthly = BalanceLookup::for_month_ends(&accounts, start, end, today).await?;

    for day in [
        date(2026, 1, 31),
        date(2026, 2, 28),
        date(2026, 3, 31),
        today,
        date(2026, 4, 30),
    ] {
        for (position, account) in accounts.iter().enumerate() {
            let id = account.id;
            assert_eq!(
                monthly.balance_at(id, day),
                daily.balance_at(id, day),
                "account {position} on {day}"
            );
            assert_eq!(
                monthly.has_history_on(id, day).await?,
                daily.has_history_on(id, day).await?,
                "account {position} on {day}"
            );
            if account.r#type.supports_invested_amount() {
                assert_eq!(
                    monthly.invested_amount_at(id, day),
                    daily.invested_amount_at(id, day),
                    "account {position} on {day}"
                );
            }
        }
    }

    Ok(())
}
