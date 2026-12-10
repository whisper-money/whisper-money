//! `App\Services\CreditCards\CreditCardStatementService`: what a credit card will charge next, and
//! when, from its statement dates and its own ledger. Computed on every read and never written
//! back, so nothing it says can be counted twice anywhere else.
//!
//! The accounts page reads [`CreditCardStatements::usage_by_account`]; the account page (B2c), the
//! dashboard (C1) and API v1 (D7) will read [`CreditCardStatements::present_for`] and
//! [`CreditCardStatements::live_usage_for`].

pub mod schedule;

use std::collections::{BTreeMap, HashMap};

use laravel::db::{self, FromRow};
use laravel::str::Uuid;
use laravel::time::ToSpan;
use laravel::time::civil::Date;
use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::enums::{AccountType, CategoryType};
use crate::models::concerns::{Archivable, SoftDeletes};
use crate::models::{Account, CreditCardDetail, User};
use crate::services::exchange_rates::ExchangeRates;
pub use schedule::{NextPayment, StatementCycle, StatementSchedule};

/// Where a card stands against its limit over the window still to be charged, with the running
/// total day by day: PHP's `credit_card_usage`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Usage {
    pub limit: Option<i64>,
    pub used: i64,
    pub available: Option<i64>,
    pub period_from: Date,
    pub period_to: Date,
    pub daily: Vec<DailyUsage>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DailyUsage {
    pub date: Date,
    pub used: i64,
}

/// A repayment booked in the window, with the statement it pays.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Payment {
    pub transaction_id: Uuid,
    pub date: Date,
    pub amount: i64,
    #[serde(flatten)]
    pub statement: StatementCycle,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct NextPaymentFigures {
    #[serde(flatten)]
    pub cycle: StatementCycle,
    pub amount: i64,
    pub is_final: bool,
    pub paid: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CycleFigures {
    #[serde(flatten)]
    pub cycle: StatementCycle,
    pub amount: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PreviousStatement {
    #[serde(flatten)]
    pub cycle: StatementCycle,
    pub purchases: i64,
    pub paid: i64,
    pub pending: i64,
    pub has_recorded_purchases: bool,
}

/// The estimate a card's statement dates give: PHP's `credit_card_statement`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Statement {
    pub next_payment: NextPaymentFigures,
    pub current_cycle: CycleFigures,
    pub payments: Vec<Payment>,
    pub previous_statement: PreviousStatement,
}

/// What `figuresOn` returns: the estimate (`None` while the card has no statement dates) and the
/// usage.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Figures {
    pub credit_card_statement: Option<Statement>,
    pub credit_card_usage: Usage,
}

/// A row of the card's ledger with its category's type, so repayments can be told apart without
/// another query.
#[derive(Clone, Debug, FromRow)]
struct LedgerRow {
    id: Uuid,
    category_id: Option<Uuid>,
    amount: i64,
    currency_code: String,
    transaction_date: Date,
    source_date: Option<Date>,
    category_type: Option<CategoryType>,
}

impl LedgerRow {
    /// Read on the date the bank booked it: users move `transaction_date` to tidy their cashflow,
    /// while `source_date` keeps the bank's.
    fn booked_on(&self) -> Date {
        self.source_date.unwrap_or(self.transaction_date)
    }

    /// Repays the card instead of ending up on a statement: a row in a transfer category, or an
    /// uncategorized inflow, which on a card is almost always the repayment itself.
    fn is_repayment(&self) -> bool {
        self.category_type == Some(CategoryType::Transfer) || (self.category_id.is_none() && self.amount > 0)
    }
}

/// The service, holding the exchange rates it has read (PHP's request-scoped
/// `ExchangeRateService`).
#[derive(Default)]
pub struct CreditCardStatements {
    rates: ExchangeRates,
}

impl CreditCardStatements {
    /// The usage of every credit card among `accounts`, keyed by account id in their order, for
    /// the lists that show a card's usage instead of its balance: `usageByAccount`. Like PHP, it
    /// serializes as an empty list when there is no card.
    ///
    /// # Errors
    ///
    /// Fails when the details, the ledger or the exchange rates can't be read.
    pub async fn usage_by_account(&mut self, accounts: &[Account], user: &User) -> laravel::Result<Value> {
        let today = user.local_today();
        let cards: Vec<&Account> = accounts
            .iter()
            .filter(|account| account.r#type == AccountType::CreditCard)
            .collect();
        let details = details_of(&cards).await?;

        let mut usage = Map::new();
        for card in cards {
            let figures = self.figures_on(card, details.get(&card.id), today).await?;
            usage.insert(card.id.to_string(), serde_json::to_value(figures.credit_card_usage)?);
        }

        Ok(if usage.is_empty() {
            json!([])
        } else {
            Value::Object(usage)
        })
    }

    /// The usage of every live credit card of the user, across all of their spaces, in the order
    /// the accounts list shows them: `liveUsageFor`.
    ///
    /// # Errors
    ///
    /// Fails when the cards, their ledger or the exchange rates can't be read.
    pub async fn live_usage_for(&mut self, user: &User) -> laravel::Result<Vec<(Account, Usage)>> {
        let cards = Account::query()
            .filter(
                Account::user_id.eq(user.id)
                    & Account::r#type.eq(AccountType::CreditCard)
                    & Account::not_archived()
                    & Account::not_deleted(),
            )
            .with(Account::credit_card_detail)
            .order_by(Account::position)
            .order_by(Account::name)
            .get()
            .await?;
        let today = user.local_today();

        let mut usage = Vec::with_capacity(cards.len());
        for card in cards {
            let detail = card.credit_card_detail.try_loaded().cloned().flatten();
            let figures = self.figures_on(&card, detail.as_ref(), today).await?;
            usage.push((card, figures.credit_card_usage));
        }

        Ok(usage)
    }

    /// The credit card fields an account row carries: the detail, the statement estimate and the
    /// usage on a credit card, nothing at all on any other account: `presentFor`.
    ///
    /// # Errors
    ///
    /// Fails when the detail, the ledger or the exchange rates can't be read.
    pub async fn present_for(&mut self, account: &Account, user: &User) -> laravel::Result<Map<String, Value>> {
        if account.r#type != AccountType::CreditCard {
            return Ok(Map::new());
        }

        let detail = match account.credit_card_detail.try_loaded() {
            Some(detail) => detail.clone(),
            None => account.credit_card_detail().first().await?,
        };
        let figures = self.figures_on(account, detail.as_ref(), user.local_today()).await?;

        let mut fields = Map::new();
        fields.insert(
            "credit_card_detail".to_owned(),
            detail.map_or(Value::Null, |detail| {
                json!({
                    "statement_closing_date": detail.statement_closing_date,
                    "payment_due_date": detail.payment_due_date,
                    "statement_frequency": detail.statement_frequency,
                    "credit_limit": detail.credit_limit,
                })
            }),
        );
        if let Value::Object(figures) = serde_json::to_value(figures)? {
            fields.extend(figures);
        }

        Ok(fields)
    }

    /// What a credit card's ledger says as of `today`: `figuresOn`.
    ///
    /// Usage covers what is still to be charged: from the statement paid next (a closed one not
    /// charged yet, or else the open cycle) through the open cycle; the calendar month without
    /// statement dates. Rows booked after today are left out. Repayments made on a statement
    /// inside that window bring usage down from the day they were booked (or the window's first
    /// day), floored at zero; those made on the statement before it are left out, and without
    /// statement dates none is subtracted.
    ///
    /// # Errors
    ///
    /// Fails when the ledger or the exchange rates can't be read.
    pub async fn figures_on(
        &mut self,
        account: &Account,
        detail: Option<&CreditCardDetail>,
        today: Date,
    ) -> laravel::Result<Figures> {
        let schedule = StatementSchedule::from_detail(detail);
        let next_payment = schedule.map(|schedule| schedule.next_payment_on(today));
        let current_cycle = schedule.map(|schedule| schedule.open_cycle_on(today));
        let previous_statement = schedule
            .zip(next_payment)
            .map(|(schedule, next)| schedule.closed_cycle_before(next.cycle.period_from));

        let from = next_payment.map_or_else(|| today.first_of_month(), |next| next.cycle.period_from);
        let to = current_cycle.map_or_else(|| today.last_of_month(), |cycle| cycle.closing_date);
        let payments_from = previous_statement.map_or(from, |previous| from.min(previous.due_date));

        let rows = self
            .ledger_rows(
                account,
                previous_statement.map_or(from, |previous| previous.period_from),
                to,
            )
            .await?;
        let currency = account.currency_code.as_str();
        let mut transactions = Vec::new();
        let mut repayments = Vec::new();
        for row in rows {
            let amount = self.convert(&row, currency).await?;
            if row.is_repayment() {
                repayments.push((row, amount));
            } else {
                transactions.push((row, amount));
            }
        }

        let payments = schedule.map_or_else(Vec::new, |schedule| {
            payments_between(repayments, &schedule, payments_from, today)
        });

        let in_window = payments_in_window(&payments, from);
        let statement = match (next_payment, current_cycle, previous_statement) {
            (Some(next), Some(current), Some(previous)) => Some(Statement {
                next_payment: NextPaymentFigures {
                    cycle: next.cycle,
                    amount: amount_to_pay(&transactions, &next.cycle),
                    is_final: next.is_final,
                    paid: paid_on(&payments, &next.cycle),
                },
                current_cycle: CycleFigures {
                    cycle: current,
                    amount: amount_to_pay(&transactions, &current),
                },
                previous_statement: previous_statement_summary(account, previous, &transactions, &payments).await?,
                payments,
            }),
            _ => None,
        };

        let limit = detail.and_then(|detail| detail.credit_limit);

        Ok(Figures {
            credit_card_statement: statement,
            credit_card_usage: usage(&transactions, &in_window, from, to, today, limit),
        })
    }

    /// The card's live rows booked between two dates, with the exchange rates of the days they
    /// need read at once.
    async fn ledger_rows(&mut self, account: &Account, from: Date, to: Date) -> laravel::Result<Vec<LedgerRow>> {
        let rows = db::query!(
            "SELECT transactions.id, transactions.category_id, transactions.amount, transactions.currency_code,
                    transactions.transaction_date, transactions.source_date, categories.type AS category_type
             FROM transactions
             LEFT JOIN categories ON categories.id = transactions.category_id AND categories.deleted_at IS NULL
             WHERE transactions.account_id = {account.id} AND transactions.deleted_at IS NULL
               AND COALESCE(transactions.source_date, transactions.transaction_date) BETWEEN {from} AND {to}"
        )
        .select_as::<LedgerRow>()
        .await?;

        let currency = account.currency_code.as_str();
        let dates: Vec<Date> = rows
            .iter()
            .filter(|row| !source_currency(row, currency).eq_ignore_ascii_case(currency))
            .map(|row| row.transaction_date)
            .collect();
        if !dates.is_empty() {
            self.rates.preload(currency, &dates).await?;
        }

        Ok(rows)
    }

    /// The whole amount in the card's currency, whatever share of the card the user owns, because
    /// the bank charges all of it: `convertFullTransactionAmount`.
    async fn convert(&mut self, row: &LedgerRow, currency: &str) -> laravel::Result<i64> {
        self.rates
            .convert(
                source_currency(row, currency),
                currency,
                row.amount,
                row.transaction_date,
            )
            .await
    }
}

/// The card's own currency books a row without one (`sourceCurrency`).
fn source_currency<'a>(row: &'a LedgerRow, currency: &'a str) -> &'a str {
    if row.currency_code.is_empty() {
        currency
    } else {
        &row.currency_code
    }
}

async fn details_of(cards: &[&Account]) -> laravel::Result<HashMap<Uuid, CreditCardDetail>> {
    if cards.is_empty() {
        return Ok(HashMap::new());
    }

    let ids: Vec<Uuid> = cards.iter().map(|card| card.id).collect();
    Ok(CreditCardDetail::query()
        .filter(CreditCardDetail::account_id.is_in(ids))
        .get()
        .await?
        .into_iter()
        .map(|detail| (detail.account_id, detail))
        .collect())
}

/// The repayments booked from `from` through `today`, oldest first, each with the statement it
/// pays.
fn payments_between(
    mut repayments: Vec<(LedgerRow, i64)>,
    schedule: &StatementSchedule,
    from: Date,
    today: Date,
) -> Vec<Payment> {
    repayments.retain(|(row, _)| row.amount > 0 && (from..=today).contains(&row.booked_on()));
    repayments.sort_by_key(|(row, _)| row.booked_on());

    repayments
        .into_iter()
        .map(|(row, amount)| Payment {
            transaction_id: row.id,
            date: row.booked_on(),
            amount,
            statement: schedule.statement_paid_on(row.booked_on()),
        })
        .collect()
}

fn paid_on(payments: &[Payment], statement: &StatementCycle) -> i64 {
    payments
        .iter()
        .filter(|payment| payment.statement.closing_date == statement.closing_date)
        .map(|payment| payment.amount)
        .sum()
}

/// The payments made on a statement from `from` on, which pay purchases inside the usage window,
/// each dated no earlier than `from`.
fn payments_in_window(payments: &[Payment], from: Date) -> Vec<(Date, i64)> {
    payments
        .iter()
        .filter(|payment| payment.statement.period_from >= from)
        .map(|payment| (payment.date.max(from), payment.amount))
        .collect()
}

/// What the cycle adds up to as an amount to pay: purchases are negative on the ledger, so the
/// signed sum is flipped, and refunds bring it down.
fn amount_to_pay(transactions: &[(LedgerRow, i64)], cycle: &StatementCycle) -> i64 {
    -transactions
        .iter()
        .filter(|(row, _)| cycle.contains(row.booked_on()))
        .map(|(_, amount)| amount)
        .sum::<i64>()
}

async fn previous_statement_summary(
    account: &Account,
    statement: StatementCycle,
    transactions: &[(LedgerRow, i64)],
    payments: &[Payment],
) -> laravel::Result<PreviousStatement> {
    let purchases = amount_to_pay(transactions, &statement);
    let paid = paid_on(payments, &statement);

    Ok(PreviousStatement {
        cycle: statement,
        purchases,
        paid,
        pending: (purchases - paid).max(0),
        has_recorded_purchases: has_recorded_purchases_by(account, &statement, transactions, paid).await?,
    })
}

/// Whether the card has any purchase booked by the end of `statement`. Looks back in SQL only when
/// the statement itself is empty and something was paid on it: an empty statement nobody paid has
/// nothing to explain. The earlier rows come in chunks until the first purchase, so
/// [`LedgerRow::is_repayment`] stays the one rule.
async fn has_recorded_purchases_by(
    account: &Account,
    statement: &StatementCycle,
    transactions: &[(LedgerRow, i64)],
    paid: i64,
) -> laravel::Result<bool> {
    if transactions
        .iter()
        .any(|(row, _)| row.booked_on() <= statement.closing_date)
    {
        return Ok(true);
    }
    if paid == 0 {
        return Ok(false);
    }

    const CHUNK: u64 = 100;
    let mut offset = 0;
    loop {
        let earlier = db::query!(
            "SELECT transactions.id, transactions.category_id, transactions.amount, transactions.currency_code,
                    transactions.transaction_date, transactions.source_date, categories.type AS category_type
             FROM transactions
             LEFT JOIN categories ON categories.id = transactions.category_id AND categories.deleted_at IS NULL
             WHERE transactions.account_id = {account.id} AND transactions.deleted_at IS NULL
               AND COALESCE(transactions.source_date, transactions.transaction_date) < {statement.period_from}
             ORDER BY transactions.id
             LIMIT {CHUNK} OFFSET {offset}"
        )
        .select_as::<LedgerRow>()
        .await?;
        if earlier.iter().any(|row| !row.is_repayment()) {
            return Ok(true);
        }
        if (earlier.len() as u64) < CHUNK {
            return Ok(false);
        }
        offset += CHUNK;
    }
}

/// The running total of what the card has drawn day by day from `from` through `today`, less what
/// `payments` repaid, floored at zero every day so a payment larger than what the card recorded
/// never hides the purchases that come after it.
fn usage(
    transactions: &[(LedgerRow, i64)],
    payments: &[(Date, i64)],
    from: Date,
    to: Date,
    today: Date,
    limit: Option<i64>,
) -> Usage {
    let mut net_by_day: BTreeMap<Date, i64> = BTreeMap::new();
    for (row, amount) in transactions {
        *net_by_day.entry(row.booked_on()).or_default() -= amount;
    }
    for (date, amount) in payments {
        *net_by_day.entry(*date).or_default() -= amount;
    }

    let mut used = 0;
    let mut daily = Vec::new();
    let mut day = from;
    while day <= today {
        used = (used + net_by_day.get(&day).copied().unwrap_or(0)).max(0);
        daily.push(DailyUsage { date: day, used });
        day += 1.day();
    }

    Usage {
        limit,
        used,
        available: limit.map(|limit| limit - used),
        period_from: from,
        period_to: to,
        daily,
    }
}
