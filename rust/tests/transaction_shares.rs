//! A transaction's own share of the user, over its account's, in the figures PHP works out in
//! process: the in-process tests of `TransactionShareFiguresTest.php`, `TransactionShareTest.php`,
//! `SharedAccountOwnershipTest.php` and `Forecast/ForecastTransactionShareTest.php`. What goes
//! through HTTP runs from PHP and, over random users, in `transaction_shares_parity.rs`.

use app::enums::{AccountType, BudgetNotificationType, CategoryType};
use app::jobs::ReassignTransactionsToBudgets;
use app::mail::BudgetNotificationEmail;
use app::models::{Account, AccountBalance, Budget, BudgetPeriod, BudgetTransaction, Category, Transaction, User};
use app::services::budget_transactions::BudgetTransactions;
use app::services::forecast::backtest::observer::{self, Cutoffs};
use app::services::forecast::backtest::series;
use app::services::forecast::{history, past, recurring, review, spike_detector};
use app::support::ownership_share::OwnershipShare;
use laravel::mail;
use laravel::model::{create, update};
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::{Date, date};
use serde_json::{Value, json};

const TODAY: Date = date(2026, 11, 26);

/// `transaction shares`: the account's share, the row's own in hundredths of a percent, the row's
/// amount and the user's part of it, as a positive spend.
const SHARES: [(i8, Option<i64>, i64, i64); 7] = [
    (100, Some(5_000), -80_000, 40_000),
    (50, Some(10_000), -80_000, 80_000),
    (50, Some(2_500), -80_000, 20_000),
    (50, Some(0), -80_000, 0),
    (50, None, -80_000, 40_000),
    (100, Some(3_571), -3_333, 1_190),
    (100, Some(1_250), -2_004, 251),
];

/// The same of an 8,000.00 charge, for the forecast.
const FORECAST_SHARES: [(i8, Option<i64>, i64); 4] = [
    (100, Some(2_500), 200_000),
    (50, Some(8_000), 640_000),
    (50, Some(0), 0),
    (50, None, 400_000),
];

fn percent(hundredths: i64) -> Decimal {
    Decimal::from(hundredths) / Decimal::from(100)
}

struct Owner {
    user: User,
    groceries: Category,
}

async fn an_owner(app: &Application) -> laravel::Result<Owner> {
    app.travel_to("2026-11-26T12:00:00Z".parse::<Timestamp>()?);
    let user = create!(User::factory().onboarded() { currency_code: "EUR" }).await?;
    // The personal space is provisioned after the insert: read the row back.
    let user = User::find_or_fail(user.id).await?;
    let food = create!(Category::factory() { user_id: user.id, r#type: CategoryType::Expense }).await?;
    let groceries =
        create!(Category::factory().child_of(&food) { user_id: user.id, r#type: CategoryType::Expense }).await?;

    Ok(Owner { user, groceries })
}

async fn account(owner: &Owner, share: i8) -> laravel::Result<Account> {
    create!(Account::factory() {
        user_id: owner.user.id,
        r#type: AccountType::Checking,
        currency_code: "EUR",
        ownership_percentage: share,
    })
    .await
}

async fn row(
    account: &Account,
    on: Date,
    category: Option<&Category>,
    amount: i64,
    share: Option<i64>,
) -> laravel::Result<Transaction> {
    create!(Transaction::factory() {
        user_id: account.user_id,
        account_id: account.id,
        category_id: category.map(|category| category.id),
        description: "COMPRA COMPARTIDA",
        transaction_date: on,
        amount,
        currency_code: "EUR",
        ownership_percentage: share.map(percent),
    })
    .await
}

/// The month's expense as the figures weighed in Rust (the cashflow) and in SQL (the dashboard)
/// report it.
async fn expense_in_every_figure(app: &Application, user: &User) -> [Value; 5] {
    let period = "from=2026-11-01&to=2026-11-30";
    let mut figures = Vec::new();
    for (uri, pointer) in [
        (format!("/api/cashflow/summary?{period}"), "/current/expense"),
        (format!("/api/cashflow/sankey?{period}"), "/total_expense"),
        (format!("/api/cashflow/breakdown?{period}&type=expense"), "/total"),
        (format!("/api/dashboard/monthly-spending?{period}"), "/current"),
        (format!("/api/dashboard/top-categories?{period}"), "/0/amount"),
    ] {
        let answer: Value = app.get(&uri).acting_as(user).await.assert_ok().json();
        figures.push(answer.pointer(pointer).cloned().unwrap_or_else(|| json!(0)));
    }

    figures.try_into().expect("five figures")
}

#[laravel::test]
async fn accounts_are_fully_owned_by_default(app: Application) -> laravel::Result<()> {
    let owner = an_owner(&app).await?;
    let account = create!(Account::factory() { user_id: owner.user.id }).await?;
    let account = Account::find_or_fail(account.id).await?;

    assert_eq!(account.ownership_percentage, 100);
    assert!(!account.ownership_applies_to_balance);

    Ok(())
}

#[test]
fn a_share_rounds_each_amount_half_away_from_zero() {
    for (amount, share, expected) in [
        (-3_333, Some(10_000), -3_333),
        (-3_333, None, -3_333),
        (-3_333, Some(0), 0),
        (-3_333, Some(3_571), -1_190),
        (-2_004, Some(1_250), -251),
        (2_004, Some(1_250), 251),
    ] {
        let own = share.map(percent);

        assert_eq!(OwnershipShare::effective(own.as_ref(), None).of(amount), expected);
    }
}

#[laravel::test]
async fn every_figure_weighs_a_transaction_by_its_own_share_first(app: Application) -> laravel::Result<()> {
    for (account_share, share, amount, expected) in SHARES {
        let owner = an_owner(&app).await?;
        let account = account(&owner, account_share).await?;
        row(&account, TODAY, Some(&owner.groceries), amount, share).await?;

        assert_eq!(
            expense_in_every_figure(&app, &owner.user).await,
            [(); 5].map(|()| json!(expected)),
            "{share:?} on an account at {account_share} %"
        );
    }

    Ok(())
}

#[laravel::test]
async fn rows_of_one_account_are_weighed_apart_and_round_per_row(app: Application) -> laravel::Result<()> {
    // Half of 1.01 is 0.51 on each row; halving the 2.02 total would give 1.01.
    let apart = [(-1_000, Some(5_000)), (-1_000, Some(1_000)), (-1_000, None)];
    let identical = [(-101, Some(5_000)), (-101, Some(5_000))];
    for (rows, expected) in [(&apart[..], 1_600), (&identical[..], 102)] {
        let owner = an_owner(&app).await?;
        let account = account(&owner, 100).await?;
        for (amount, share) in rows {
            row(&account, TODAY, Some(&owner.groceries), *amount, *share).await?;
        }

        assert_eq!(
            expense_in_every_figure(&app, &owner.user).await,
            [(); 5].map(|()| json!(expected))
        );
    }

    Ok(())
}

/// A budget over this month's groceries, limited to 1,000.00.
async fn budget_period(owner: &Owner) -> laravel::Result<(Budget, BudgetPeriod)> {
    let budget = create!(Budget::factory() { user_id: owner.user.id }).await?;
    budget.categories().attach([owner.groceries.id]).await?;
    let period = create!(BudgetPeriod::factory() {
        budget_id: budget.id,
        start_date: date(2026, 11, 1),
        end_date: date(2026, 11, 30),
        allocated_amount: 100_000_i64,
    })
    .await?;

    Ok((budget, period))
}

async fn assign(transaction: &Transaction) -> laravel::Result<()> {
    BudgetTransactions::default()
        .assign_transaction(transaction.clone(), true)
        .await
}

/// The one snapshot the period holds.
async fn snapshot(period: &BudgetPeriod) -> laravel::Result<i64> {
    let amounts = BudgetTransaction::query()
        .filter(BudgetTransaction::budget_period_id.eq(period.id))
        .pluck(BudgetTransaction::amount)
        .await?;
    assert_eq!(amounts.len(), 1);

    Ok(amounts[0])
}

#[laravel::test]
async fn budget_snapshots_and_their_email_hold_the_transaction_share(app: Application) -> laravel::Result<()> {
    for (account_share, share, amount, expected) in SHARES {
        let owner = an_owner(&app).await?;
        let (budget, period) = budget_period(&owner).await?;
        let account = account(&owner, account_share).await?;
        let transaction = row(&account, TODAY, Some(&owner.groceries), amount, share).await?;

        assign(&transaction).await?;
        assert_eq!(snapshot(&period).await?, expected, "assigned");

        // The job writes the snapshot back, even when the share is none of it.
        BudgetTransaction::query()
            .filter(BudgetTransaction::transaction_id.eq(transaction.id))
            .delete()
            .await?;
        ReassignTransactionsToBudgets {
            transaction_ids: vec![transaction.id],
            notify: false,
        }
        .dispatch()
        .await?;
        assert_eq!(snapshot(&period).await?, expected, "reassigned");

        BudgetTransactions::default()
            .assign_historical_transactions_to_period(&period)
            .await?;
        assert_eq!(snapshot(&period).await?, expected, "backfilled");

        let mut transaction = transaction;
        transaction.load(Transaction::account).await?;
        let shown = app::support::money::format(expected, "EUR");
        let fake = mail::fake();
        mail::to(owner.user.email.as_str())
            .queue(BudgetNotificationEmail {
                user: owner.user.clone(),
                budget,
                period,
                spent: expected,
                r#type: BudgetNotificationType::NewTransaction,
                transaction: Some(transaction),
            })
            .await?;
        // The charge and what the period spent.
        fake.assert_queued_where::<BudgetNotificationEmail>(|queued| {
            queued.html().unwrap_or_default().matches(&shown).count() >= 2
        });
    }

    Ok(())
}

#[laravel::test]
async fn a_new_share_rewrites_the_snapshots_as_assigning_them_would_and_rearms_the_alerts(
    app: Application,
) -> laravel::Result<()> {
    let owner = an_owner(&app).await?;
    let (_, mut period) = budget_period(&owner).await?;
    let mut account = account(&owner, 50).await?;
    let mut transaction = row(&account, TODAY, Some(&owner.groceries), -3_333, Some(3_571)).await?;
    assign(&transaction).await?;
    assert_eq!(snapshot(&period).await?, 1_190);

    // The account's share leaves a transaction with its own alone.
    update!(account {
        ownership_percentage: 100_i8
    })
    .await?;
    BudgetTransactions::default()
        .reweigh_account_snapshots(&account)
        .await?;
    assert_eq!(snapshot(&period).await?, 1_190);

    for (share, expected) in [(Some(10_000), 3_333), (Some(3_571), 1_190), (None, 3_333)] {
        update!(period {
            close_to_limit_notified: true,
            over_limit_notified: true
        })
        .await?;
        update!(transaction {
            ownership_percentage: share.map(percent)
        })
        .await?;
        BudgetTransactions::default()
            .reweigh_transaction_snapshots(vec![transaction.id])
            .await?;

        assert_eq!(snapshot(&period).await?, expected);
        period = BudgetPeriod::find_or_fail(period.id).await?;
        assert!(!period.close_to_limit_notified && !period.over_limit_notified);
    }

    Ok(())
}

#[laravel::test]
async fn a_deleted_accounts_share_still_weighs_its_snapshots(app: Application) -> laravel::Result<()> {
    let owner = an_owner(&app).await?;
    let (_, period) = budget_period(&owner).await?;
    let mut account = account(&owner, 50).await?;
    let transaction = row(&account, TODAY, Some(&owner.groceries), -80_000, None).await?;
    update!(account {
        deleted_at: laravel::now()
    })
    .await?;

    ReassignTransactionsToBudgets {
        transaction_ids: vec![transaction.id],
        notify: true,
    }
    .dispatch()
    .await?;

    assert_eq!(snapshot(&period).await?, 40_000);

    Ok(())
}

#[laravel::test]
async fn the_forecast_reads_each_transaction_at_the_owners_share_of_it(app: Application) -> laravel::Result<()> {
    for (account_share, share, expected) in FORECAST_SHARES {
        let owner = an_owner(&app).await?;
        let space_id = owner.user.current_space_id.expect("a current space");
        let account = account(&owner, account_share).await?;
        row(&account, date(2026, 11, 10), Some(&owner.groceries), -800_000, share).await?;

        let rows = history::transactions(owner.user.id, space_id, date(2026, 11, 1), TODAY, None).await?;
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].owner_share_of(rows[0].amount), -expected);

        let months = past::for_accounts(owner.user.id, space_id, &[&account], TODAY, 12).await?;
        let current = months[&account.id].last().expect("this month");
        assert_eq!(
            (current.month.as_str(), current.expenses, current.income),
            ("2026-11", expected, 0)
        );
    }

    Ok(())
}

#[laravel::test]
async fn the_uncategorized_money_counts_the_owners_share(app: Application) -> laravel::Result<()> {
    for (account_share, share, expected) in FORECAST_SHARES {
        let owner = an_owner(&app).await?;
        let space_id = owner.user.current_space_id.expect("a current space");
        let account = account(&owner, account_share).await?;
        row(&account, date(2026, 10, 10), None, -800_000, share).await?;
        row(&account, date(2026, 10, 12), Some(&owner.groceries), -10_000, None).await?;

        let warned = review::present(&owner.user, space_id, None).await?["uncategorized"].clone();

        // A 0 % row moved nothing of the user's, so nothing is left to warn about.
        let monthly = (expected > 0).then_some(expected / 3);
        assert_eq!(warned["monthlyAmount"], json!(monthly));
        assert_eq!(warned.is_null(), expected == 0);
    }

    Ok(())
}

#[laravel::test]
async fn a_spike_is_judged_on_the_owners_share_of_the_charge(app: Application) -> laravel::Result<()> {
    for (account_share, share, expected) in FORECAST_SHARES {
        let owner = an_owner(&app).await?;
        let space_id = owner.user.current_space_id.expect("a current space");
        let own = account(&owner, 100).await?;
        for month in 5..=10 {
            for day in [3_i8, 10, 17, 24] {
                let amount = -8_000 - i64::from(day) * 10;
                row(&own, date(2026, month, day), Some(&owner.groceries), amount, None).await?;
            }
        }
        let shared = account(&owner, account_share).await?;
        let charge = row(&shared, date(2026, 11, 20), Some(&owner.groceries), -800_000, share).await?;

        let spikes: Vec<_> = spike_detector::detect(&owner.user, space_id, Some(TODAY))
            .await?
            .iter()
            .map(|spike| (spike.transaction_id, spike.amount))
            .collect();

        let judged = if expected == 0 {
            vec![]
        } else {
            vec![(charge.id, expected)]
        };
        assert_eq!(spikes, judged);
    }

    Ok(())
}

#[laravel::test]
async fn the_backtest_measures_against_the_owners_share_of_what_moved(app: Application) -> laravel::Result<()> {
    for (account_share, share, expected) in FORECAST_SHARES {
        let owner = an_owner(&app).await?;
        let space_id = owner.user.current_space_id.expect("a current space");
        let account = account(&owner, account_share).await?;
        create!(AccountBalance::factory() {
            account_id: account.id,
            balance_date: date(2026, 6, 30),
            balance: 1_000_000_i64,
        })
        .await?;
        row(&account, date(2026, 10, 10), Some(&owner.groceries), -800_000, share).await?;

        let cutoffs = Cutoffs::from([(date(2026, 10, 1), vec![1])]);
        let actual = observer::observe(&owner.user, space_id, &cutoffs, date(2026, 10, 31))
            .await?
            .into_iter()
            .find(|observation| observation.series == series::EXPENSE_MONTH)
            .map(|observation| observation.actual);

        // Nothing forecast and nothing of the user's spent leaves no observation.
        assert_eq!(actual, (expected > 0).then_some(expected));
    }

    Ok(())
}

#[laravel::test]
async fn a_recurring_charge_is_what_the_bank_bills_whatever_the_share(app: Application) -> laravel::Result<()> {
    let owner = an_owner(&app).await?;
    let space_id = owner.user.current_space_id.expect("a current space");
    let account = account(&owner, 50).await?;
    let mut charges = Vec::new();
    for month in 6..=11 {
        charges.push(row(&account, date(2026, month, 15), Some(&owner.groceries), -1_099, None).await?);
    }

    for share in [None, Some(0)] {
        for charge in &mut charges {
            update!(charge {
                ownership_percentage: share.map(percent)
            })
            .await?;
        }
        let found = recurring::for_user(owner.user.id, space_id, TODAY).await?;

        assert_eq!(found.iter().map(|charge| charge.amount).collect::<Vec<_>>(), [1_099]);
    }

    Ok(())
}
