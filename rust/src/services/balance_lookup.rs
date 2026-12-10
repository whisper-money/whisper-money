//! `App\Services\BalanceLookup`: every balance a chart asks for over a range of dates, read in a
//! handful of queries and answered from memory.

use std::collections::{HashMap, HashSet};

use laravel::db::{self, FromRow};
use laravel::str::Uuid;
use laravel::time::civil::Date;

use crate::models::concerns::SoftDeletes;
use crate::models::{Account, Transaction};

/// Values keyed by day, sorted by that day: `App\Support\DatedSeries`.
#[derive(Debug, Default)]
struct DatedSeries(Vec<(Date, i64)>);

impl DatedSeries {
    fn first(&self) -> Option<(Date, i64)> {
        self.0.first().copied()
    }

    /// The value of the last day on or before `date`; `None` when every day comes after it.
    fn value_on_or_before(&self, date: Date) -> Option<i64> {
        let after = self.0.partition_point(|(day, _)| *day <= date);

        after.checked_sub(1).map(|index| self.0[index].1)
    }
}

#[derive(FromRow)]
struct BalanceRow {
    account_id: Uuid,
    balance_date: Date,
    balance: i64,
    invested_amount: Option<i64>,
}

/// An account's balances from just before a range to its end, and, for an account first
/// photographed inside the range, the movements that walk its first balance back.
#[derive(Debug, Default)]
pub struct BalanceLookup {
    range_start: Option<Date>,
    balances: HashMap<Uuid, DatedSeries>,
    invested: HashMap<Uuid, DatedSeries>,
    running_net: HashMap<Uuid, DatedSeries>,
    accounts_with_movements: HashSet<Uuid>,
    first_known_day_in_range: HashMap<Uuid, Date>,
    moved_before_range: Option<HashSet<Uuid>>,
}

impl BalanceLookup {
    /// Loads the accounts' balances from `range_start` to `range_end`, seeded with the last one
    /// before the range (and the last invested amount before it), each scaled to the owner's share
    /// on an account whose share applies to its balance: `forAccounts`.
    ///
    /// # Errors
    ///
    /// Fails when the balances, accounts or transactions can't be read.
    pub async fn for_accounts(account_ids: &[Uuid], range_start: Date, range_end: Date) -> laravel::Result<Self> {
        let mut lookup = Self {
            range_start: Some(range_start),
            ..Self::default()
        };
        if account_ids.is_empty() {
            return Ok(lookup);
        }

        let carry_forward = by_account(seeds_before(account_ids, range_start, false).await?);
        let invested_carry_forward = by_account(seeds_before(account_ids, range_start, true).await?);
        let in_range = by_account(
            db::query!(
                "SELECT account_id, balance_date, balance, invested_amount FROM account_balances
                 WHERE account_id IN ({...account_ids}) AND balance_date BETWEEN {range_start} AND {range_end}
                 ORDER BY balance_date"
            )
            .select_as::<BalanceRow>()
            .await?,
        );

        let shared: HashMap<Uuid, Account> = Account::query()
            .filter(
                Account::id.is_in(account_ids.to_vec())
                    & Account::ownership_applies_to_balance.eq(true)
                    & Account::not_deleted(),
            )
            .get()
            .await?
            .into_iter()
            .map(|account| (account.id, account))
            .collect();

        let walk_back: Vec<Uuid> = account_ids
            .iter()
            .copied()
            .filter(|id| !carry_forward.contains_key(id) && in_range.contains_key(id))
            .collect();
        let daily_net = daily_net_for(&walk_back, range_start, range_end).await?;
        lookup.accounts_with_movements = daily_net.keys().copied().collect();
        let quiet: Vec<Uuid> = walk_back
            .iter()
            .copied()
            .filter(|id| !daily_net.contains_key(id))
            .collect();
        lookup
            .accounts_with_movements
            .extend(accounts_that_moved_before(&quiet, range_start).await?);

        for id in account_ids {
            let share = |amount: i64| shared.get(id).map_or(amount, |account| account.share_of_amount(amount));
            let in_range = in_range.get(id).map(Vec::as_slice).unwrap_or_default();
            let seed = carry_forward.get(id).and_then(|rows| rows.first());
            let invested_seed = invested_carry_forward.get(id).and_then(|rows| rows.first());

            let balances = seed
                .into_iter()
                .chain(in_range)
                .map(|row| (row.balance_date, share(row.balance)));
            let invested = invested_seed
                .into_iter()
                .chain(in_range)
                .filter_map(|row| row.invested_amount.map(|invested| (row.balance_date, share(invested))));
            let mut running = 0;
            let running_net = daily_net.get(id).into_iter().flatten().map(|(day, amount)| {
                running += share(*amount);
                (*day, running)
            });

            lookup.balances.insert(*id, DatedSeries(balances.collect()));
            lookup.invested.insert(*id, DatedSeries(invested.collect()));
            lookup.running_net.insert(*id, DatedSeries(running_net.collect()));
        }

        for id in walk_back {
            let first_balance_day = lookup.balances[&id].first().map(|(day, _)| day);
            let first_movement_day = daily_net.get(&id).and_then(|days| days.first()).map(|(day, _)| *day);
            if let Some(first) = first_balance_day.into_iter().chain(first_movement_day).min() {
                lookup.first_known_day_in_range.insert(id, first);
            }
        }

        Ok(lookup)
    }

    /// The account's balance on `date`: the last one recorded on or before it. Before the first
    /// one, an account that moved is walked back through its movements since, while one that never
    /// moved reads 0, rather than repeating a later balance over months nobody recorded.
    ///
    /// # Panics
    ///
    /// When the balance would have to be walked back past the start of the loaded range.
    #[must_use]
    pub fn balance_at(&self, account_id: Uuid, date: Date) -> i64 {
        let Some(balances) = self.balances.get(&account_id) else {
            return 0;
        };

        if let Some(earlier) = balances.value_on_or_before(date) {
            return earlier;
        }

        let Some((first_day, first_balance)) = balances.first() else {
            return 0;
        };

        assert!(
            self.range_start.is_none_or(|start| date >= start),
            "Balances were loaded from {:?}, so none can be walked back to {date}.",
            self.range_start,
        );

        if !self.accounts_with_movements.contains(&account_id) {
            return 0;
        }

        first_balance - self.net_after(account_id, date, first_day)
    }

    /// The invested amount on `date`: the last one recorded on or before it.
    #[must_use]
    pub fn invested_amount_at(&self, account_id: Uuid, date: Date) -> Option<i64> {
        self.invested.get(&account_id)?.value_on_or_before(date)
    }

    /// Whether anything is known about the account's balance on `date`: it has one, and either
    /// was seeded before the range, or `date` comes on or after its first balance or movement in
    /// the range, or it moved before the range.
    ///
    /// # Errors
    ///
    /// Fails when the transactions before the range can't be read.
    pub async fn has_history_on(&mut self, account_id: Uuid, date: Date) -> laravel::Result<bool> {
        if self
            .balances
            .get(&account_id)
            .is_none_or(|balances| balances.0.is_empty())
        {
            return Ok(false);
        }

        let Some(first_known_day) = self.first_known_day_in_range.get(&account_id) else {
            return Ok(true);
        };
        if date >= *first_known_day {
            return Ok(true);
        }

        if self.moved_before_range.is_none() {
            let ids: Vec<Uuid> = self.first_known_day_in_range.keys().copied().collect();
            let start = self.range_start.unwrap_or(date);
            self.moved_before_range = Some(accounts_that_moved_before(&ids, start).await?.into_iter().collect());
        }

        Ok(self
            .moved_before_range
            .as_ref()
            .is_some_and(|moved| moved.contains(&account_id)))
    }

    fn net_after(&self, account_id: Uuid, from: Date, to: Date) -> i64 {
        let Some(running_net) = self.running_net.get(&account_id) else {
            return 0;
        };

        running_net.value_on_or_before(to).unwrap_or(0) - running_net.value_on_or_before(from).unwrap_or(0)
    }
}

/// Each account's latest balance before `start` (with an invested amount, when `invested`).
async fn seeds_before(account_ids: &[Uuid], start: Date, invested: bool) -> laravel::Result<Vec<BalanceRow>> {
    let rows = if invested {
        db::query!(
            "SELECT ab.account_id, ab.balance_date, ab.balance, ab.invested_amount FROM account_balances ab
             JOIN (SELECT account_id, MAX(balance_date) AS max_date FROM account_balances
                   WHERE account_id IN ({...account_ids}) AND balance_date < {start} AND invested_amount IS NOT NULL
                   GROUP BY account_id) latest
               ON ab.account_id = latest.account_id AND ab.balance_date = latest.max_date
             WHERE ab.account_id IN ({...account_ids})"
        )
        .select_as::<BalanceRow>()
        .await?
    } else {
        db::query!(
            "SELECT ab.account_id, ab.balance_date, ab.balance, ab.invested_amount FROM account_balances ab
             JOIN (SELECT account_id, MAX(balance_date) AS max_date FROM account_balances
                   WHERE account_id IN ({...account_ids}) AND balance_date < {start}
                   GROUP BY account_id) latest
               ON ab.account_id = latest.account_id AND ab.balance_date = latest.max_date
             WHERE ab.account_id IN ({...account_ids})"
        )
        .select_as::<BalanceRow>()
        .await?
    };

    Ok(rows)
}

fn by_account(rows: Vec<BalanceRow>) -> HashMap<Uuid, Vec<BalanceRow>> {
    let mut grouped: HashMap<Uuid, Vec<BalanceRow>> = HashMap::new();
    for row in rows {
        grouped.entry(row.account_id).or_default().push(row);
    }

    grouped
}

/// The net of each account's movements per day inside the range, onboarding estimates left out,
/// by day in order.
async fn daily_net_for(
    account_ids: &[Uuid],
    start: Date,
    end: Date,
) -> laravel::Result<HashMap<Uuid, Vec<(Date, i64)>>> {
    if account_ids.is_empty() {
        return Ok(HashMap::new());
    }

    let movements = Transaction::query()
        .filter(
            Transaction::account_id.is_in(account_ids.to_vec())
                & Transaction::transaction_date.ge(start)
                & Transaction::transaction_date.le(end)
                & Transaction::not_deleted()
                & Transaction::without_estimates(),
        )
        .order_by(Transaction::transaction_date)
        .get()
        .await?;

    let mut daily: HashMap<Uuid, Vec<(Date, i64)>> = HashMap::new();
    for movement in movements {
        let days = daily.entry(movement.account_id).or_default();
        match days.last_mut() {
            Some((day, total)) if *day == movement.transaction_date => *total += movement.amount,
            _ => days.push((movement.transaction_date, movement.amount)),
        }
    }

    Ok(daily)
}

/// The accounts, deleted ones included, with a movement before `start` that isn't an estimate.
async fn accounts_that_moved_before(account_ids: &[Uuid], start: Date) -> laravel::Result<Vec<Uuid>> {
    if account_ids.is_empty() {
        return Ok(Vec::new());
    }

    let moved = Transaction::query()
        .filter(
            Transaction::account_id.is_in(account_ids.to_vec())
                & Transaction::transaction_date.lt(start)
                & Transaction::not_deleted()
                & Transaction::without_estimates(),
        )
        .distinct()
        .pluck(Transaction::account_id)
        .await?;

    Ok(moved)
}
