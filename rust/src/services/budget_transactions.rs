//! `App\Services\BudgetTransactionService`: which budget periods a transaction counts towards, and
//! the `budget_transactions` snapshots that record what it counts there.
//!
//! A transaction belongs in every period covering its date whose budget tracks its category (or
//! an ancestor of it) or one of its labels, as long as the budget wasn't archived on or before
//! that day. When none does, a running catch-all budget absorbs it if it is an expense no other
//! budget claims over the catch-all period. Each snapshot holds the owner's share of the amount in
//! the owner's currency, negated so an expense counts as positive spending.
//!
//! Partial (left to B9b-2): the budget emails an assignment sends (`BudgetNotificationService`),
//! and what only the repair commands run: `catchAllDrift()`, the public `resnapshot()`,
//! `foreignCurrencySnapshots()` and `withLimitAlertsSent()`.

use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, HashMap, HashSet};

use laravel::db;
use laravel::model::{ModelList, Relation, row, update};
use laravel::str::Uuid;
use laravel::time::civil::Date;
use laravel::time::{Timestamp, tz};

use crate::enums::CategoryType;
use crate::models::concerns::SoftDeletes;
use crate::models::{Account, Budget, BudgetPeriod, BudgetTransaction, Category, Label, Transaction};
use crate::services::exchange_rates::ExchangeRates;

/// How many transactions a backfill reads per batch.
const CHUNK_SIZE: usize = 500;

/// What a budget takes away from a catch-all period: its categories (not expanded to their
/// children) and labels, dated before `until` when the budget was archived.
#[derive(Clone, Debug)]
struct Claim {
    categories: Vec<Uuid>,
    labels: Vec<Uuid>,
    until: Option<Date>,
}

impl Claim {
    fn covers(&self, day: Date, category_match_ids: &[Uuid], label_ids: &[Uuid]) -> bool {
        if self.until.is_some_and(|until| day >= until) {
            return false;
        }

        intersects(&self.categories, category_match_ids) || intersects(&self.labels, label_ids)
    }
}

/// The periods a transaction belongs in and the amount its snapshots hold.
struct Assignment {
    transaction_id: Uuid,
    period_ids: Vec<Uuid>,
    amount: i64,
}

/// One instance serves one batch, job or command, memoizing the exchange rates it reads.
#[derive(Default)]
pub struct BudgetTransactions {
    rates: ExchangeRates,
}

impl BudgetTransactions {
    /// Puts the transaction in exactly the periods it belongs in: `assignTransaction()`.
    ///
    /// # Errors
    ///
    /// Fails when the budgets or the transaction can't be read, or the snapshots can't be written.
    pub async fn assign_transaction(&mut self, transaction: Transaction) -> laravel::Result<()> {
        self.assign_transactions(vec![transaction]).await
    }

    /// [`assign_transaction`](Self::assign_transaction) for a batch, reading each user's category
    /// tree, periods and catch-all claims once, and writing in one deadlock-retried database
    /// transaction: `assignTransactions()`. A transaction listed twice is written once; one whose
    /// owner is gone is left alone.
    ///
    /// # Errors
    ///
    /// As [`assign_transaction`](Self::assign_transaction).
    pub async fn assign_transactions(&mut self, mut transactions: Vec<Transaction>) -> laravel::Result<()> {
        transactions
            .load_missing((
                Transaction::labels,
                Transaction::account,
                Transaction::user,
                Transaction::category,
            ))
            .await?;
        transactions.retain(|transaction| !transaction.user.is_deleted());

        let candidates_by_user = candidate_periods(&transactions).await?;
        let mut parent_maps: HashMap<Uuid, HashMap<Uuid, Option<Uuid>>> = HashMap::new();
        let mut claims_by_period: HashMap<Uuid, Vec<Claim>> = HashMap::new();
        let mut assignments: BTreeMap<Uuid, Assignment> = BTreeMap::new();

        for transaction in &transactions {
            let category_match_ids = match transaction.category_id {
                Some(category_id) => {
                    let map = match parent_maps.entry(transaction.user_id) {
                        Entry::Occupied(entry) => entry.into_mut(),
                        Entry::Vacant(entry) => entry.insert(parent_map(transaction.user_id).await?),
                    };
                    ancestor_and_self_ids(category_id, map)
                }
                None => Vec::new(),
            };
            let day = transaction.transaction_date;
            let candidates: Vec<&BudgetPeriod> = candidates_by_user
                .get(&transaction.user_id)
                .into_iter()
                .flatten()
                .filter(|period| {
                    period.start_date <= day
                        && period.end_date >= day
                        && period
                            .budget
                            .archived_at
                            .is_none_or(|archived_at| utc_date(archived_at) > day)
                })
                .collect();
            let label_ids: Vec<Uuid> = transaction.labels.iter().map(|label| label.id).collect();

            let mut period_ids = tracked_period_ids(&candidates, &category_match_ids, &label_ids);
            if period_ids.is_empty() && is_expense(transaction) {
                period_ids = catch_all_period_ids(
                    transaction,
                    &candidates,
                    &category_match_ids,
                    &label_ids,
                    &mut claims_by_period,
                )
                .await?;
            }
            let amount = if period_ids.is_empty() {
                0
            } else {
                let currency = transaction.user.currency_code.clone();
                self.snapshot_amount(transaction, &currency).await?
            };

            assignments.insert(
                transaction.id,
                Assignment {
                    transaction_id: transaction.id,
                    period_ids,
                    amount,
                },
            );
        }

        apply_assignments(&assignments.into_values().collect::<Vec<_>>()).await?;

        Ok(())
    }

    /// Takes a transaction out of every budget: `unassignTransaction()`.
    ///
    /// # Errors
    ///
    /// Fails when the snapshots can't be deleted.
    pub async fn unassign_transaction(transaction: &Transaction) -> laravel::Result<u64> {
        BudgetTransaction::query()
            .filter(BudgetTransaction::transaction_id.eq(transaction.id))
            .delete()
            .await
    }

    /// Stops an archived budget counting from its archive day on: drops the rows it holds for
    /// transactions dated that day or later, so the catch-all can take them without counting them
    /// twice (`releaseFromArchiveDay()`). What it counted before stays. Returns the rows dropped,
    /// none for a running budget.
    ///
    /// # Errors
    ///
    /// Fails when the snapshots can't be deleted.
    pub async fn release_from_archive_day(budget: &Budget) -> laravel::Result<u64> {
        match rows_from_archive_day(budget) {
            Some(rows) => rows.delete().await,
            None => Ok(0),
        }
    }

    /// How many rows [`release_from_archive_day`](Self::release_from_archive_day) would drop
    /// (`countFromArchiveDay()`).
    ///
    /// # Errors
    ///
    /// Fails when the snapshots can't be counted.
    pub async fn count_from_archive_day(budget: &Budget) -> laravel::Result<u64> {
        match rows_from_archive_day(budget) {
            Some(rows) => rows.count().await,
            None => Ok(0),
        }
    }

    /// Records every transaction of the period's dates its budget takes in, refreshing snapshots
    /// whose amount is off: `assignHistoricalTransactionsToPeriod()`. Silent, like every
    /// backfill. Returns how many snapshots were newly created.
    ///
    /// # Errors
    ///
    /// Fails when the budget or the transactions can't be read, or the snapshots can't be written.
    pub async fn assign_historical_transactions_to_period(&mut self, period: &BudgetPeriod) -> laravel::Result<usize> {
        let Some(budget) = live_budget(period).await? else {
            return Ok(0);
        };
        let currency = budget.user.currency_code.clone();
        let transaction_ids = historical_transaction_ids(&budget, period).await?;
        tracing::info!(
            budget_id = %budget.id,
            budget_period_id = %period.id,
            count = transaction_ids.len(),
            "Found transactions to process in date range"
        );

        let mut created = 0;
        for chunk in transaction_ids.chunks(CHUNK_SIZE) {
            let transactions = Transaction::query()
                .filter(Transaction::id.is_in(chunk.to_vec()))
                .order_by(Transaction::id)
                .with(Transaction::account)
                .get()
                .await?;
            self.preload_rates(&transactions, &currency).await?;

            let mut rows = Vec::with_capacity(transactions.len());
            for transaction in &transactions {
                rows.push(Assignment {
                    transaction_id: transaction.id,
                    period_ids: vec![period.id],
                    amount: self.snapshot_amount(transaction, &currency).await?,
                });
            }
            created += upsert_snapshots(&rows).await?.len();
        }

        Ok(created)
    }

    /// Brings a catch-all period back in line with what it should absorb today: releases the rows
    /// another budget claims by now, then backfills the ones nothing claims any more:
    /// `rebuildCatchAllPeriod()`. Returns how many rows were released and how many absorbed.
    ///
    /// # Errors
    ///
    /// As [`assign_historical_transactions_to_period`](Self::assign_historical_transactions_to_period).
    pub async fn rebuild_catch_all_period(&mut self, period: &BudgetPeriod) -> laravel::Result<(u64, usize)> {
        let Some(budget) = live_budget(period).await?.filter(|budget| budget.is_catch_all) else {
            return Ok((0, 0));
        };

        let absorbing: HashSet<Uuid> = historical_transaction_ids(&budget, period).await?.into_iter().collect();
        let stale: Vec<Uuid> = BudgetTransaction::query()
            .filter(BudgetTransaction::budget_period_id.eq(period.id))
            .get()
            .await?
            .into_iter()
            .filter(|row| !absorbing.contains(&row.transaction_id))
            .map(|row| row.id)
            .collect();
        let mut released = 0;
        for chunk in stale.chunks(CHUNK_SIZE) {
            released += BudgetTransaction::query()
                .filter(BudgetTransaction::id.is_in(chunk.to_vec()))
                .delete()
                .await?;
        }

        Ok((released, self.assign_historical_transactions_to_period(period).await?))
    }

    /// Rewrites every snapshot of the account's transactions after its ownership share changed,
    /// then clears the limit alerts of the periods they count towards: `reweighAccountSnapshots()`.
    /// Rows booked in the owner's currency are rewritten in one SQL update, rounding as
    /// [`Account::share_of_amount`] does (MySQL rounds half away from zero too); the others need
    /// a rate per day and are re-snapshotted one by one. Returns the rows rewritten.
    ///
    /// # Errors
    ///
    /// Fails when the snapshots can't be read or written.
    pub async fn reweigh_account_snapshots(&mut self, account: &Account) -> laravel::Result<u64> {
        let account_id = account.id;
        let mut reweighed = db::query!(
            "update budget_transactions
             join transactions on transactions.id = budget_transactions.transaction_id
             join accounts on accounts.id = transactions.account_id
             join users on users.id = transactions.user_id
             set budget_transactions.amount = -(round(transactions.amount * accounts.ownership_percentage / 100))
             where accounts.id = {account_id}
             and budget_transactions.amount <> -(round(transactions.amount * accounts.ownership_percentage / 100))
             and lower(coalesce(nullif(transactions.currency_code, ''), nullif(accounts.currency_code, ''), users.currency_code)) = lower(users.currency_code)"
        )
        .update()
        .await?;

        let foreign_ids: Vec<Uuid> = db::query!(
            "select budget_transactions.id from budget_transactions
             join transactions on transactions.id = budget_transactions.transaction_id
             join accounts on accounts.id = transactions.account_id
             join users on users.id = transactions.user_id
             where accounts.id = {account_id}
             and not (lower(coalesce(nullif(transactions.currency_code, ''), nullif(accounts.currency_code, ''), users.currency_code)) = lower(users.currency_code))"
        )
        .select()
        .await?
        .iter()
        .map(|row| row.try_get("id"))
        .collect::<Result<_, _>>()?;
        for chunk in foreign_ids.chunks(CHUNK_SIZE) {
            reweighed += self.resnapshot(chunk).await?;
        }

        if reweighed > 0 {
            update!(BudgetPeriod::query().filter(
                (BudgetPeriod::close_to_limit_notified.eq(true) | BudgetPeriod::over_limit_notified.eq(true))
                    & BudgetPeriod::budget_transactions.exists_where(
                        BudgetTransaction::transaction.exists_where(Transaction::account_id.eq(account_id))
                    ),
            ) {
                close_to_limit_notified: false,
                over_limit_notified: false,
            })
            .await?;
        }

        Ok(reweighed)
    }

    /// Rewrites the given snapshots from their transactions as they stand now, in their owner's
    /// currency, leaving alone those already right and those whose transaction or owner is gone
    /// (`resnapshot()` over one chunk). Returns how many changed.
    async fn resnapshot(&mut self, snapshot_ids: &[Uuid]) -> laravel::Result<u64> {
        let rows = BudgetTransaction::query()
            .filter(BudgetTransaction::id.is_in(snapshot_ids.to_vec()))
            .with(BudgetTransaction::transaction.with((Transaction::account, Transaction::user)))
            .get()
            .await?;

        let mut changed = 0;
        for mut row in rows {
            let transaction = &row.transaction;
            if transaction.user.is_deleted() {
                continue;
            }
            let currency = transaction.user.currency_code.clone();
            let amount = self.snapshot_amount(transaction, &currency).await?;
            if amount != row.amount {
                update!(row { amount }).await?;
                changed += 1;
            }
        }

        Ok(changed)
    }

    /// The owner's share of the transaction in `currency`, converted with its day's rate as the
    /// cashflow converts it (unconverted on a day without one), and negated.
    async fn snapshot_amount(&mut self, transaction: &Transaction, currency: &str) -> laravel::Result<i64> {
        let source = source_currency(transaction, currency).to_owned();
        let converted = self
            .rates
            .convert(&source, currency, transaction.amount, transaction.transaction_date)
            .await?;
        let owned = transaction
            .account
            .try_loaded()
            .map_or(converted, |account| account.share_of_amount(converted));

        Ok(-owned)
    }

    async fn preload_rates(&mut self, transactions: &[Transaction], currency: &str) -> laravel::Result<()> {
        let dates: Vec<Date> = transactions
            .iter()
            .filter(|transaction| !source_currency(transaction, currency).eq_ignore_ascii_case(currency))
            .map(|transaction| transaction.transaction_date)
            .collect();
        if dates.is_empty() {
            return Ok(());
        }

        self.rates.preload(currency, &dates).await
    }
}

/// The transaction's currency, else its account's, else the owner's (`sourceCurrency()`).
fn source_currency<'a>(transaction: &'a Transaction, currency: &'a str) -> &'a str {
    let account_currency = transaction
        .account
        .try_loaded()
        .map(|account| account.currency_code.as_str());

    [Some(transaction.currency_code.as_str()), account_currency]
        .into_iter()
        .flatten()
        .find(|code| !code.is_empty())
        .unwrap_or(currency)
}

/// The budget's rows for live transactions dated on or after its archive day, `None` while it
/// runs (`rowsFromArchiveDay()`).
fn rows_from_archive_day(budget: &Budget) -> Option<db::Builder<BudgetTransaction>> {
    let archive_day = utc_date(budget.archived_at?);

    Some(
        BudgetTransaction::query().filter(
            BudgetTransaction::budget_period.exists_where(BudgetPeriod::budget_id.eq(budget.id))
                & BudgetTransaction::transaction
                    .exists_where(Transaction::transaction_date.ge(archive_day) & Transaction::not_deleted()),
        ),
    )
}

/// The period's budget unless it was deleted, with its categories, labels and owner loaded.
async fn live_budget(period: &BudgetPeriod) -> laravel::Result<Option<Budget>> {
    Budget::query()
        .filter(Budget::id.eq(period.budget_id) & Budget::not_deleted())
        .with((Budget::categories, Budget::labels, Budget::user))
        .first()
        .await
}

/// Every period of each user's budgets overlapping the dates of that user's transactions, whose
/// budget wasn't archived on or before the earliest of them, with the budget's categories and
/// labels loaded (`periodsOverlapping()`).
async fn candidate_periods(transactions: &[Transaction]) -> laravel::Result<HashMap<Uuid, Vec<BudgetPeriod>>> {
    let mut ranges: HashMap<Uuid, (Date, Date)> = HashMap::new();
    for transaction in transactions {
        let day = transaction.transaction_date;
        let range = ranges.entry(transaction.user_id).or_insert((day, day));
        *range = (range.0.min(day), range.1.max(day));
    }

    let mut periods = HashMap::new();
    for (user_id, (from, to)) in ranges {
        let budget_counts = Budget::user_id.eq(user_id)
            & Budget::not_deleted()
            & (Budget::archived_at.is_null() | db::raw!("date(budgets.archived_at) > {from}"));
        let user_periods = BudgetPeriod::query()
            .filter(BudgetPeriod::overlapping(from, to) & BudgetPeriod::budget.exists_where(budget_counts))
            .with(BudgetPeriod::budget.with((Budget::categories, Budget::labels)))
            .get()
            .await?;
        periods.insert(user_id, user_periods);
    }

    Ok(periods)
}

/// The candidate periods whose budget tracks the transaction's category (or an ancestor of it)
/// or one of its labels (`trackedPeriodIds()`).
fn tracked_period_ids(candidates: &[&BudgetPeriod], category_match_ids: &[Uuid], label_ids: &[Uuid]) -> Vec<Uuid> {
    candidates
        .iter()
        .filter(|period| {
            let budget = &period.budget;
            let category_ids: Vec<Uuid> = budget.categories.iter().map(|category| category.id).collect();
            let budget_label_ids: Vec<Uuid> = budget.labels.iter().map(|label| label.id).collect();

            intersects(&category_ids, category_match_ids) || intersects(&budget_label_ids, label_ids)
        })
        .map(|period| period.id)
        .collect()
}

/// Booked to a live expense category: the only rows a catch-all absorbs.
fn is_expense(transaction: &Transaction) -> bool {
    transaction.category_id.is_some() && transaction.category_type() == Some(CategoryType::Expense)
}

/// The running catch-all periods among the candidates over which no other budget claims the
/// transaction (`catchAllPeriodIds()`), reading each period's claims once per batch.
async fn catch_all_period_ids(
    transaction: &Transaction,
    candidates: &[&BudgetPeriod],
    category_match_ids: &[Uuid],
    label_ids: &[Uuid],
    claims_by_period: &mut HashMap<Uuid, Vec<Claim>>,
) -> laravel::Result<Vec<Uuid>> {
    let mut period_ids = Vec::new();
    for period in candidates {
        if !period.budget.is_catch_all || period.budget.archived_at.is_some() {
            continue;
        }
        let claims = match claims_by_period.entry(period.id) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => entry.insert(claims_over_period(transaction.user_id, period).await?),
        };
        let claimed = claims
            .iter()
            .any(|claim| claim.covers(transaction.transaction_date, category_match_ids, label_ids));
        if !claimed {
            period_ids.push(period.id);
        }
    }

    Ok(period_ids)
}

/// What the user's other budgets claim away from a catch-all period: one claim per budget with a
/// period overlapping it that wasn't archived on or before its start (`claimsOverPeriod()`).
async fn claims_over_period(user_id: Uuid, period: &BudgetPeriod) -> laravel::Result<Vec<Claim>> {
    let start = period.start_date;
    let budgets = Budget::query()
        .filter(
            Budget::user_id.eq(user_id)
                & Budget::is_catch_all.eq(false)
                & Budget::not_deleted()
                & (Budget::archived_at.is_null() | db::raw!("date(budgets.archived_at) > {start}"))
                & Budget::periods.exists_where(BudgetPeriod::overlapping(period.start_date, period.end_date)),
        )
        .with((Budget::categories, Budget::labels))
        .get()
        .await?;

    Ok(budgets
        .iter()
        .map(|budget| Claim {
            categories: budget.categories.iter().map(|category| category.id).collect(),
            labels: budget.labels.iter().map(|label| label.id).collect(),
            until: budget.archived_at.map(utc_date),
        })
        .collect())
}

/// The ids of the live transactions a period of `budget` takes in when backfilled
/// (`historicalQuery()`): for a catch-all, the expenses no claim covers; otherwise those whose
/// category (children included) or label the budget tracks.
async fn historical_transaction_ids(budget: &Budget, period: &BudgetPeriod) -> laravel::Result<Vec<Uuid>> {
    let in_period = Transaction::user_id.eq(budget.user_id)
        & Transaction::transaction_date.between(period.start_date, period.end_date)
        & Transaction::not_deleted();

    if !budget.is_catch_all {
        let category_ids: Vec<Uuid> = budget.categories.iter().map(|category| category.id).collect();
        let categories = Category::expand(budget.user_id, &category_ids).await?;
        let labels: Vec<Uuid> = budget.labels.iter().map(|label| label.id).collect();

        return Transaction::query()
            .filter(
                in_period
                    & (Transaction::category_id.is_in(categories)
                        | Transaction::labels.exists_where(Label::id.is_in(labels))),
            )
            .order_by(Transaction::id)
            .pluck(Transaction::id)
            .await;
    }

    let mut claims = Vec::new();
    for claim in claims_over_period(budget.user_id, period).await? {
        let categories: HashSet<Uuid> = Category::expand(budget.user_id, &claim.categories)
            .await?
            .into_iter()
            .collect();
        claims.push((categories, claim));
    }
    let expenses = Transaction::query()
        .filter(
            in_period
                & Transaction::category_id.is_not_null()
                & Transaction::category.exists_where(Category::r#type.eq(CategoryType::Expense)),
        )
        .order_by(Transaction::id)
        .with(Transaction::labels)
        .get()
        .await?;

    Ok(expenses
        .into_iter()
        .filter(|transaction| {
            !claims.iter().any(|(categories, claim)| {
                claim.until.is_none_or(|until| transaction.transaction_date < until)
                    && (transaction.category_id.is_some_and(|id| categories.contains(&id))
                        || transaction.labels.iter().any(|label| claim.labels.contains(&label.id)))
            })
        })
        .map(|transaction| transaction.id)
        .collect())
}

/// Writes planned assignments so each transaction ends up with a snapshot in exactly its periods,
/// atomically and retried on deadlocks (`applyAssignments()`). Returns the periods each
/// transaction was newly added to, which the budget emails will announce (B9b).
async fn apply_assignments(assignments: &[Assignment]) -> laravel::Result<HashMap<Uuid, Vec<Uuid>>> {
    if assignments.is_empty() {
        return Ok(HashMap::new());
    }

    db::transaction_with_attempts(5, async |_| {
        let transaction_ids: Vec<Uuid> = assignments.iter().map(|assignment| assignment.transaction_id).collect();
        // Locked in id order, so two batches sharing rows queue up instead of deadlocking.
        Transaction::query()
            .filter(Transaction::id.is_in(transaction_ids))
            .order_by(Transaction::id)
            .lock_for_update()
            .pluck(Transaction::id)
            .await?;

        delete_stale_snapshots(assignments).await?;
        upsert_snapshots(assignments).await
    })
    .await
}

/// Drops each transaction's snapshots in periods it no longer belongs in, one delete per distinct
/// set of periods.
async fn delete_stale_snapshots(assignments: &[Assignment]) -> laravel::Result<()> {
    let mut groups: BTreeMap<Vec<Uuid>, Vec<Uuid>> = BTreeMap::new();
    for assignment in assignments {
        let mut period_ids = assignment.period_ids.clone();
        period_ids.sort_unstable();
        groups.entry(period_ids).or_default().push(assignment.transaction_id);
    }

    for (period_ids, transaction_ids) in groups {
        let mut stale = BudgetTransaction::query().filter(BudgetTransaction::transaction_id.is_in(transaction_ids));
        if !period_ids.is_empty() {
            stale = stale.filter(BudgetTransaction::budget_period_id.is_not_in(period_ids));
        }
        stale.delete().await?;
    }

    Ok(())
}

/// Inserts the missing snapshots and refreshes those whose amount changed, leaving the rest
/// untouched, `updated_at` included (`upsertSnapshots()`). Returns the periods each transaction
/// was newly added to.
async fn upsert_snapshots(assignments: &[Assignment]) -> laravel::Result<HashMap<Uuid, Vec<Uuid>>> {
    let wanted: Vec<(Uuid, Uuid, i64)> = assignments
        .iter()
        .flat_map(|assignment| {
            assignment
                .period_ids
                .iter()
                .map(|period_id| (assignment.transaction_id, *period_id, assignment.amount))
        })
        .collect();
    if wanted.is_empty() {
        return Ok(HashMap::new());
    }

    let transaction_ids: HashSet<Uuid> = wanted.iter().map(|row| row.0).collect();
    let period_ids: HashSet<Uuid> = wanted.iter().map(|row| row.1).collect();
    let existing: HashMap<(Uuid, Uuid), i64> = BudgetTransaction::query()
        .filter(
            BudgetTransaction::transaction_id.is_in(transaction_ids.into_iter().collect::<Vec<_>>())
                & BudgetTransaction::budget_period_id.is_in(period_ids.into_iter().collect::<Vec<_>>()),
        )
        .get()
        .await?
        .into_iter()
        .map(|row| ((row.transaction_id, row.budget_period_id), row.amount))
        .collect();

    let mut created: HashMap<Uuid, Vec<Uuid>> = HashMap::new();
    let changed: Vec<&(Uuid, Uuid, i64)> = wanted
        .iter()
        .filter(
            |(transaction_id, period_id, amount)| match existing.get(&(*transaction_id, *period_id)) {
                None => {
                    created.entry(*transaction_id).or_default().push(*period_id);
                    true
                }
                Some(stored) => stored != amount,
            },
        )
        .collect();
    if changed.is_empty() {
        return Ok(created);
    }

    let rows = changed.into_iter().map(|(transaction_id, budget_period_id, amount)| {
        row!(BudgetTransaction {
            transaction_id: *transaction_id,
            budget_period_id: *budget_period_id,
            amount: *amount,
        })
    });
    BudgetTransaction::upsert(
        rows,
        (BudgetTransaction::transaction_id, BudgetTransaction::budget_period_id),
        (BudgetTransaction::amount,),
    )
    .await?;

    Ok(created)
}

/// Each of the user's live categories with its parent (`CategoryTree::parentMap()`).
async fn parent_map(user_id: Uuid) -> laravel::Result<HashMap<Uuid, Option<Uuid>>> {
    Ok(Category::query()
        .filter(Category::user_id.eq(user_id) & Category::not_deleted())
        .get()
        .await?
        .into_iter()
        .map(|category| (category.id, category.parent_id))
        .collect())
}

/// The category and its ancestors, nearest first (`ancestorAndSelfIds()`). A parent missing from
/// the map (deleted) is still listed, and ends the walk.
fn ancestor_and_self_ids(category_id: Uuid, parent_map: &HashMap<Uuid, Option<Uuid>>) -> Vec<Uuid> {
    let mut chain = Vec::new();
    let mut current = Some(category_id);
    while let Some(id) = current
        && chain.len() <= Category::MAX_DEPTH
    {
        chain.push(id);
        current = parent_map.get(&id).copied().flatten();
    }

    chain
}

/// The day an instant falls on in the app's timezone (UTC), as `toDateString()` and MySQL's
/// `date()` read `archived_at`.
fn utc_date(at: Timestamp) -> Date {
    at.to_zoned_datetime(tz::TimeZone::UTC).date()
}

fn intersects(left: &[Uuid], right: &[Uuid]) -> bool {
    left.iter().any(|id| right.contains(id))
}
