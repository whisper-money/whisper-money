//! `App\Services\CashflowAggregateQuery` and `CashflowSummaryService::forComparedPeriods`: a window
//! of transactions added up in SQL for the cashflow figures, grouped by everything the cashflow
//! rules read (account, category, currency and, for uncategorized rows, the sign).
//!
//! The totals match the row-by-row path to the cent: a row that needs a currency conversion or the
//! owner's share of a partly owned account keeps its own date and amount in the group key, so
//! identical rows collapse into one group whose single conversion is multiplied by the count.
//!
//! Left for the cashflow page (C2): `aggregateByMonth` and `forMonths`.

use std::collections::HashMap;

use laravel::db::{self, Condition, FromRow, col};
use laravel::str::Uuid;
use laravel::time::civil::Date;
use serde_json::{Value, json};

use crate::enums::{AccountType, CategoryType};
use crate::models::concerns::SoftDeletes;
use crate::models::{Account, Category, Transaction};
use crate::services::exchange_rates::ExchangeRates;
use crate::services::period::Period;

/// Nobody keeps more than everything that came in, however refunds push the formula.
const MAX_SAVINGS_RATE: f64 = 100.0;

/// One group of transactions every cashflow figure treats the same way, in the user's currency at
/// the owner's share. It stands in for its rows: the account and category are the live ones
/// (`None` when there is none or it was deleted), and `sign` is only kept for uncategorized rows.
pub struct CashflowAggregate {
    pub category_id: Option<Uuid>,
    pub category_type: Option<CategoryType>,
    pub account_type: Option<AccountType>,
    pub sign: i64,
    pub amount: i64,
}

impl CashflowAggregate {
    /// `Transaction::isIncomeSide()`.
    #[must_use]
    pub fn is_income_side(&self) -> bool {
        self.category_type == Some(CategoryType::Income) || (self.category_id.is_none() && self.sign > 0)
    }

    /// `Transaction::isExpenseSide()`.
    #[must_use]
    pub fn is_expense_side(&self) -> bool {
        self.category_type == Some(CategoryType::Expense) || (self.category_id.is_none() && self.sign < 0)
    }

    /// `Transaction::isSetAsideAccountLeg()`.
    #[must_use]
    pub fn is_set_aside_account_leg(&self) -> bool {
        self.category_type.is_some_and(CategoryType::is_set_aside)
            && self.account_type.is_some_and(AccountType::is_set_aside)
    }

    /// `CashflowAggregate::total()`.
    pub fn total<'a>(aggregates: impl IntoIterator<Item = &'a Self>) -> i64 {
        aggregates.into_iter().map(|aggregate| aggregate.amount).sum()
    }
}

/// The groups of a window split into a period and the one compared with it: `aggregateByPeriod`
/// with `['current' => …, 'previous' => …]`.
pub struct Compared {
    pub current: Vec<CashflowAggregate>,
    pub previous: Vec<CashflowAggregate>,
}

#[derive(FromRow)]
struct Group {
    bucket: Option<String>,
    account_id: Uuid,
    category_id: Option<Uuid>,
    currency_code: Option<String>,
    amount_sign: i64,
    row_date: Option<Date>,
    row_amount: Option<i64>,
    amount_sum: i64,
    row_count: i64,
}

/// The groups of the `window` rows (an owner and a date range, at least) falling in `period` or
/// `previous`, which must not overlap, each list in the order its groups' first rows come in
/// (`transaction_date`, `id`). Rows counting towards totals only: not deleted, and not what an
/// archived account no longer contributes.
///
/// # Errors
///
/// Fails when the rows, their accounts and categories, or the rates can't be read.
pub async fn compared(
    window: Condition,
    currency: &str,
    period: Period,
    previous: Period,
) -> laravel::Result<Compared> {
    let groups = grouped_rows(window, currency, period, previous).await?;
    let accounts = live_accounts(&groups).await?;
    let categories = live_categories(&groups).await?;

    let source = |group: &Group| {
        source_currency(
            group.currency_code.as_deref(),
            accounts.get(&group.account_id),
            currency,
        )
        .to_owned()
    };
    let foreign_dates: Vec<Date> = groups
        .iter()
        .filter(|group| group.row_amount.is_some() && !source(group).eq_ignore_ascii_case(currency))
        .filter_map(|group| group.row_date)
        .collect();
    let mut rates = ExchangeRates::default();
    if !foreign_dates.is_empty() {
        rates.preload(currency, &foreign_dates).await?;
    }

    let mut compared = Compared {
        current: Vec::new(),
        previous: Vec::new(),
    };
    for group in &groups {
        let account = accounts.get(&group.account_id);
        let amount = match (group.row_amount, group.row_date) {
            (Some(row_amount), Some(row_date)) => {
                let converted = rates.convert(&source(group), currency, row_amount, row_date).await?;
                account.map_or(converted, |account| account.share_of_amount(converted)) * group.row_count
            }
            _ => group.amount_sum,
        };
        let aggregate = CashflowAggregate {
            category_id: group.category_id,
            category_type: group.category_id.and_then(|id| categories.get(&id).copied()),
            account_type: account.map(|account| account.r#type),
            sign: group.amount_sign,
            amount,
        };
        match group.bucket.as_deref() {
            Some("current") => compared.current.push(aggregate),
            Some("previous") => compared.previous.push(aggregate),
            _ => {}
        }
    }

    Ok(compared)
}

/// A period's cashflow summary alongside the one before it, in the user's currency
/// (`forComparedPeriods`): `{current, previous}`, each `{income, expense, net, savings_rate,
/// savings, investments}`.
///
/// # Errors
///
/// Fails when the rows or the rates can't be read.
pub async fn summary(user_id: Uuid, currency: &str, period: Period, previous: Period) -> laravel::Result<Value> {
    let window = Transaction::user_id.eq(user_id)
        & Transaction::transaction_date.between(previous.from.date(), period.to.date());
    let compared = compared(window, currency, period, previous).await?;

    Ok(json!({
        "current": summarize(&compared.current),
        "previous": summarize(&compared.previous),
    }))
}

/// `forAggregates`: income and expense unclamped, so a month of refunds reads negative.
fn summarize(aggregates: &[CashflowAggregate]) -> Value {
    let sum_where = |counts: &dyn Fn(&CashflowAggregate) -> bool| {
        CashflowAggregate::total(aggregates.iter().filter(|aggregate| counts(aggregate)))
    };
    let income = sum_where(&CashflowAggregate::is_income_side);
    let expense = -sum_where(&CashflowAggregate::is_expense_side);
    let set_aside = |kind: CategoryType| {
        -sum_where(&|aggregate| aggregate.category_type == Some(kind) && !aggregate.is_set_aside_account_leg())
    };

    json!({
        "income": income,
        "expense": expense,
        "net": income - expense,
        "savings_rate": savings_rate(income, expense),
        "savings": set_aside(CategoryType::Savings),
        "investments": set_aside(CategoryType::Investment),
    })
}

/// `round(($income - $expense) / $income * 100, 1)`, at most 100; PHP's integer `0` without income.
#[allow(clippy::cast_precision_loss, reason = "minor units fit an f64")]
fn savings_rate(income: i64, expense: i64) -> Value {
    if income <= 0 {
        return json!(0);
    }

    let rate = ((income - expense) as f64 / income as f64 * 100.0 * 10.0).round() / 10.0;
    if rate >= MAX_SAVINGS_RATE {
        return json!(100);
    }

    json!(rate)
}

/// The currency an amount is booked in: the row's own, else its account's, else the user's.
fn source_currency<'a>(row_currency: Option<&'a str>, account: Option<&'a Account>, currency: &'a str) -> &'a str {
    row_currency
        .filter(|code| !code.is_empty())
        .or_else(|| {
            account
                .map(|account| account.currency_code.as_str())
                .filter(|code| !code.is_empty())
        })
        .unwrap_or(currency)
}

async fn grouped_rows(
    window: Condition,
    currency: &str,
    period: Period,
    previous: Period,
) -> laravel::Result<Vec<Group>> {
    let (current_from, current_to) = (period.from.date(), period.to.date());
    let (previous_from, previous_to) = (previous.from.date(), previous.to.date());
    // A row is exact as a sum only when it is in the user's currency and its account is fully
    // owned; compared as binary so MySQL's collation can't call two codes equal PHP wouldn't...
    let row_date = db::raw!(
        "case when coalesce(accounts.ownership_percentage, 100) < 100 \
         or cast(lower(coalesce(nullif(transactions.currency_code, ''), nullif(accounts.currency_code, ''), '')) as binary) \
         <> cast(lower({currency}) as binary) then transactions.transaction_date end"
    );
    let row_amount = db::raw!(
        "case when coalesce(accounts.ownership_percentage, 100) < 100 \
         or cast(lower(coalesce(nullif(transactions.currency_code, ''), nullif(accounts.currency_code, ''), '')) as binary) \
         <> cast(lower({currency}) as binary) then transactions.amount end"
    );

    db::table("transactions")
        .join("accounts", col("accounts.id").eq(col("transactions.account_id")))
        .filter(window & Transaction::not_deleted() & counts_towards_totals())
        .select((
            db::raw!(
                "case when transactions.transaction_date between {current_from} and {current_to} then 'current' \
                 when transactions.transaction_date between {previous_from} and {previous_to} then 'previous' end"
            )
            .alias("bucket"),
            "transactions.account_id",
            "transactions.category_id",
            "transactions.currency_code",
            db::raw!("case when transactions.category_id is null then sign(transactions.amount) else 0 end")
                .alias("amount_sign"),
            row_date.alias("row_date"),
            row_amount.alias("row_amount"),
            db::raw!("cast(sum(transactions.amount) as signed)").alias("amount_sum"),
            db::raw!("count(*)").alias("row_count"),
        ))
        .group_by([
            "bucket",
            "transactions.account_id",
            "transactions.category_id",
            "transactions.currency_code",
            "amount_sign",
            "row_date",
            "row_amount",
        ])
        .order_by(db::raw!("min(concat(transactions.transaction_date, transactions.id))"))
        .get::<Group>()
        .await
}

/// `scopeWithoutArchivedAccountActivity`, over the joined `accounts`: a row dated on or after the
/// day its account was archived no longer counts.
#[must_use]
pub fn counts_towards_totals() -> Condition {
    col("accounts.archived_at").is_null() | db::raw!("transactions.transaction_date < date(accounts.archived_at)")
}

async fn live_accounts(groups: &[Group]) -> laravel::Result<HashMap<Uuid, Account>> {
    let mut ids: Vec<Uuid> = groups.iter().map(|group| group.account_id).collect();
    ids.sort_unstable();
    ids.dedup();

    Ok(Account::query()
        .filter(Account::id.is_in(ids) & Account::not_deleted())
        .get()
        .await?
        .into_iter()
        .map(|account| (account.id, account))
        .collect())
}

async fn live_categories(groups: &[Group]) -> laravel::Result<HashMap<Uuid, CategoryType>> {
    let mut ids: Vec<Uuid> = groups.iter().filter_map(|group| group.category_id).collect();
    ids.sort_unstable();
    ids.dedup();

    Ok(Category::query()
        .filter(Category::id.is_in(ids) & Category::not_deleted())
        .get()
        .await?
        .into_iter()
        .map(|category| (category.id, category.r#type))
        .collect())
}
