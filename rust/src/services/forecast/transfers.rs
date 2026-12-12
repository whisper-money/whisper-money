//! The transfers between a user's own accounts: `App\Services\Forecast\TransferPairer`, which finds
//! them, and `TransferEstimator` with `Data\TransferEstimate`, what the user usually moves each
//! month between two accounts.

use std::collections::{BTreeMap, HashMap, HashSet};

use laravel::str::Uuid;
use laravel::time::civil::Date;

use crate::enums::{AccountType, CategoryType};
use crate::models::concerns::SoftDeletes;
use crate::models::{Account, Transaction};
use crate::services::forecast::calendar::{month_key, month_start};
use crate::services::forecast::occurrences::Occurrence;
use crate::services::forecast::timing::{self, ByMonthAndDay};
use crate::services::forecast::{MEDIAN_MONTHS, history, past_months_since};
use crate::support::money::php_round;

/// One side of a transfer (`Data\TransferLeg`). Without a counterpart only this leg is in the app
/// (its category says it is a transfer, a saving or an investment).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TransferLeg {
    pub counterpart_transaction_id: Option<Uuid>,
    pub counterpart_account_id: Option<Uuid>,
}

impl TransferLeg {
    /// Whether the money moved between two of the user's accounts in the app.
    #[must_use]
    pub const fn is_internal(&self) -> bool {
        self.counterpart_account_id.is_some()
    }
}

const MAX_DAYS_APART: i32 = 2;
const MAX_DAYS_APART_FOR_CARDS: i32 = 5;

/// The transfers among the transactions, by transaction id. Two legs pair when money leaves one of
/// their accounts and the same amount, in the same currency, lands in another within two days
/// (five with a credit card); the closest in time wins. A leg filed as an expense or an income
/// never pairs; one filed as a transfer, a saving or an investment is a transfer without a
/// counterpart when nothing pairs it.
#[must_use]
pub fn pair(transactions: &[Transaction]) -> HashMap<Uuid, TransferLeg> {
    let mut incoming_by_amount: HashMap<(String, i64), Vec<&Transaction>> = HashMap::new();
    for transaction in transactions.iter().filter(|row| row.amount > 0 && can_pair(row)) {
        incoming_by_amount
            .entry((transaction.currency_code.to_uppercase(), transaction.amount))
            .or_default()
            .push(transaction);
    }

    let mut legs = HashMap::new();
    for outgoing in transactions.iter().filter(|row| row.amount < 0 && can_pair(row)) {
        let candidates = incoming_by_amount
            .get(&(outgoing.currency_code.to_uppercase(), -outgoing.amount))
            .map_or(&[][..], Vec::as_slice);
        if let Some(incoming) = closest_counterpart(outgoing, candidates, &legs) {
            legs.insert(outgoing.id, leg(Some(incoming)));
            legs.insert(incoming.id, leg(Some(outgoing)));
        }
    }

    for transaction in transactions {
        if !legs.contains_key(&transaction.id) && has_transfer_category(transaction) {
            legs.insert(transaction.id, leg(None));
        }
    }

    legs
}

fn leg(counterpart: Option<&Transaction>) -> TransferLeg {
    TransferLeg {
        counterpart_transaction_id: counterpart.map(|row| row.id),
        counterpart_account_id: counterpart.map(|row| row.account_id),
    }
}

fn closest_counterpart<'a>(
    outgoing: &Transaction,
    candidates: &[&'a Transaction],
    legs: &HashMap<Uuid, TransferLeg>,
) -> Option<&'a Transaction> {
    let mut closest = None;
    let mut closest_days = i32::MAX;

    for incoming in candidates {
        let days = (incoming.transaction_date - outgoing.transaction_date).get_days().abs();
        if days < closest_days
            && days <= max_days_apart(outgoing, incoming)
            && incoming.account_id != outgoing.account_id
            && !legs.contains_key(&incoming.id)
        {
            closest = Some(*incoming);
            closest_days = days;
        }
    }

    closest
}

fn can_pair(transaction: &Transaction) -> bool {
    !matches!(
        transaction.category_type(),
        Some(CategoryType::Expense | CategoryType::Income)
    )
}

fn has_transfer_category(transaction: &Transaction) -> bool {
    matches!(
        transaction.category_type(),
        Some(CategoryType::Transfer | CategoryType::Savings | CategoryType::Investment)
    )
}

fn max_days_apart(outgoing: &Transaction, incoming: &Transaction) -> i32 {
    let is_card = |row: &Transaction| {
        row.account
            .try_loaded()
            .is_some_and(|account| !account.is_deleted() && account.r#type == AccountType::CreditCard)
    };

    if is_card(outgoing) || is_card(incoming) {
        MAX_DAYS_APART_FOR_CARDS
    } else {
        MAX_DAYS_APART
    }
}

/// What the user usually moves from one of their accounts to another in a `Y-m` month, in
/// positive minor units (`Data\TransferEstimate`). In the start month `amount` is what is left
/// after what already moved (`moved`); `planned` is the month's whole figure. It lands on `date`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransferEstimate {
    pub from_account_id: Uuid,
    pub to_account_id: Uuid,
    pub from_account_name: String,
    pub to_account_name: String,
    pub month: String,
    pub amount: i64,
    pub planned: i64,
    pub moved: i64,
    pub date: Date,
}

impl TransferEstimate {
    /// The id its occurrences carry instead of a line's, the same every month.
    #[must_use]
    pub fn key(&self) -> String {
        format!("transfer-estimate:{}:{}", self.from_account_id, self.to_account_id)
    }

    #[must_use]
    pub fn touches(&self, account_id: Uuid) -> bool {
        self.from_account_id == account_id || self.to_account_id == account_id
    }

    /// "Payroll → Daily".
    #[must_use]
    pub fn label(&self) -> String {
        format!("{} → {}", self.from_account_name, self.to_account_name)
    }

    /// The transfer as the projector moves it, or `None` when nothing is left this month.
    #[must_use]
    pub fn to_occurrence(&self) -> Option<Occurrence> {
        (self.amount > 0).then(|| Occurrence {
            item_id: self.key(),
            account_id: self.from_account_id.to_string(),
            destination_account_id: Some(self.to_account_id.to_string()),
            date: self.date,
            occurrence_date: self.date,
            amount: -self.amount,
        })
    }
}

/// The usual transfers between the space's accounts, at least one of them included, over the
/// horizon (`TransferEstimator::estimate()`). Each pair of accounts nets what went one way against
/// what came back each month; the figure is the median of the three complete months before the
/// start (since both accounts' first transaction) and goes the way the median says. It lands
/// whole on its usual day, clamped to the month and, in the start month, to the days left.
///
/// # Errors
///
/// Fails when the history or the accounts' names can't be read.
pub async fn estimate(
    user_id: Uuid,
    space_id: Uuid,
    included: &[Account],
    start: Date,
    horizon_months: i32,
) -> laravel::Result<Vec<TransferEstimate>> {
    let moves = moves_by_pair(user_id, space_id, included, start).await?;
    if moves.is_empty() {
        return Ok(Vec::new());
    }

    let mut account_ids: Vec<Uuid> = Vec::new();
    for (from, to) in moves.iter().map(|(pair, _)| *pair) {
        for id in [from, to] {
            if !account_ids.contains(&id) {
                account_ids.push(id);
            }
        }
    }
    let first_dates = history::first_transaction_dates(user_id, &account_ids).await?;
    let names: HashMap<Uuid, String> = Account::query()
        .filter(Account::user_id.eq(user_id) & Account::id.is_in(account_ids) & Account::not_deleted())
        .get()
        .await?
        .into_iter()
        .map(|account| (account.id, account.name))
        .collect();
    let mut estimates = Vec::new();

    for ((mut from, mut to), mut by_month_and_day) in moves {
        let first = first_dates
            .get(&from)
            .copied()
            .unwrap_or(start)
            .max(first_dates.get(&to).copied().unwrap_or(start));
        let past_months = past_months_since(start, first);
        let mut median = median(&by_month_and_day, &past_months);

        if median < 0 {
            (from, to, median) = (to, from, -median);
            for days in by_month_and_day.values_mut() {
                for (_, amount) in days.iter_mut() {
                    *amount = -*amount;
                }
            }
        }

        if median > 0 {
            let moved = by_month_and_day
                .get(&month_key(start))
                .map_or(0, |days| days.iter().map(|(_, amount)| amount).sum::<i64>())
                .max(0);
            let day = timing::income_day(&by_month_and_day, &past_months).unwrap_or(1);
            let name = |id: Uuid| names.get(&id).cloned().unwrap_or_default();
            let (from_name, to_name) = (name(from), name(to));

            for offset in 0..horizon_months {
                let month_first = if offset == 0 { start } else { month_start(start, offset) };
                let already_moved = if offset == 0 { moved } else { 0 };
                let amount = (median - already_moved).max(0);
                if amount > 0 || already_moved > 0 {
                    estimates.push(TransferEstimate {
                        from_account_id: from,
                        to_account_id: to,
                        from_account_name: from_name.clone(),
                        to_account_name: to_name.clone(),
                        month: month_key(month_first),
                        amount,
                        planned: median,
                        moved: already_moved,
                        date: clamped_day(month_first, day),
                    });
                }
            }
        }
    }

    Ok(estimates)
}

/// The day in the month that starts on `first`, clamped to its last day and to `first`.
fn clamped_day(first: Date, day: i64) -> Date {
    let day = day.min(i64::from(first.days_in_month())).max(i64::from(first.day()));

    first
        .with()
        .day(i8::try_from(day).expect("a day of the month"))
        .build()
        .expect("a day of the month")
}

/// What moved between each pair of accounts, at least one of them included, by month and day, in
/// the order the pairs were first seen. A pair is its two ids in string order, and an amount is
/// positive when it went from the first to the second.
async fn moves_by_pair(
    user_id: Uuid,
    space_id: Uuid,
    included: &[Account],
    start: Date,
) -> laravel::Result<Vec<((Uuid, Uuid), ByMonthAndDay)>> {
    let transactions =
        history::estimable_transactions(user_id, space_id, month_start(start, -MEDIAN_MONTHS), start).await?;
    let legs = pair(&transactions);
    let included: HashSet<Uuid> = included.iter().map(|account| account.id).collect();
    let mut moves: Vec<((Uuid, Uuid), ByMonthAndDay)> = Vec::new();

    for transaction in &transactions {
        let from = transaction.account_id;
        let Some(to) = legs.get(&transaction.id).and_then(|leg| leg.counterpart_account_id) else {
            continue;
        };
        if transaction.amount >= 0 || (!included.contains(&from) && !included.contains(&to)) {
            continue;
        }

        let forward = from.to_string() < to.to_string();
        let key = if forward { (from, to) } else { (to, from) };
        let position = moves.iter().position(|(pair, _)| *pair == key).unwrap_or_else(|| {
            moves.push((key, BTreeMap::new()));
            moves.len() - 1
        });
        let date = transaction.transaction_date;
        let amount = if forward {
            -transaction.amount
        } else {
            transaction.amount
        };
        timing::add(
            moves[position].1.entry(month_key(date)).or_default(),
            date.day(),
            amount,
        );
    }

    Ok(moves)
}

/// The median of what each month netted, a month without a transfer counting as zero.
fn median(by_month_and_day: &ByMonthAndDay, past_months: &[String]) -> i64 {
    let totals: Vec<i64> = past_months
        .iter()
        .map(|month| {
            by_month_and_day
                .get(month)
                .map_or(0, |days| days.iter().map(|(_, amount)| amount).sum())
        })
        .collect();

    median_of(totals)
}

/// Laravel's `Collection::median()` rounded half away from zero: the middle value, or the mean of
/// the two middle ones; 0 for no values.
#[must_use]
#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    reason = "two minor-unit amounts averaged, as PHP does in floats"
)]
pub fn median_of(mut values: Vec<i64>) -> i64 {
    if values.is_empty() {
        return 0;
    }

    values.sort_unstable();
    let middle = values.len() / 2;
    if values.len() % 2 == 1 {
        values[middle]
    } else {
        php_round((values[middle - 1] + values[middle]) as f64 / 2.0) as i64
    }
}
