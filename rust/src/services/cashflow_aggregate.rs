//! A window of transactions added up in SQL for the cashflow figures, grouped by everything the
//! cashflow rules read (account, category, currency and, for uncategorized rows, the sign).
//!
//! The totals match the row-by-row path to the cent: a row that needs a currency conversion or the
//! user's share of it (its own, else its account's) keeps its own date and amount in the group key, so
//! identical rows collapse into one group whose single conversion is multiplied by the count.
//!
use std::collections::HashMap;

use laravel::db::{self, AssertSqlSafe, Builder, Condition, FromRow, Raw, Row, col};
use laravel::model::Relation;
use laravel::numeric::Decimal;
use laravel::str::Uuid;
use laravel::time::civil::Date;
use serde_json::{Value, json};

use crate::enums::{AccountType, CategoryCashflowDirection, CategoryType};
use crate::models::concerns::SoftDeletes;
use crate::models::{Account, Category, Label, Transaction};
use crate::services::exchange_rates::ExchangeRates;
use crate::services::period::Period;
use crate::services::transaction_currency::source_currency;
use crate::support::dates::{month_starts, year_month};
use crate::support::money::{json_float, round_half_away_to};
use crate::support::ownership_share::OwnershipShare;

/// Nobody keeps more than everything that came in, however refunds push the formula.
const MAX_SAVINGS_RATE: f64 = 100.0;

/// One group of transactions every cashflow figure treats the same way, in the user's currency at
/// the owner's share. It stands in for its rows: the account and category are the live ones
/// (`None` when there is none or it was deleted), and `sign` is only kept for uncategorized rows.
pub struct CashflowAggregate {
    pub category_id: Option<Uuid>,
    pub category_type: Option<CategoryType>,
    pub category_direction: Option<CategoryCashflowDirection>,
    pub account_type: Option<AccountType>,
    pub sign: i64,
    /// Whether the rows are onboarding estimates, only told by [`compared_telling_estimates`].
    pub is_estimate: bool,
    pub amount: i64,
}

impl CashflowAggregate {
    /// Whether the rows count as income: booked to an income category, or uncategorized money in.
    #[must_use]
    pub fn is_income_side(&self) -> bool {
        self.category_type == Some(CategoryType::Income) || (self.category_id.is_none() && self.sign > 0)
    }

    /// Whether the rows count as an expense: booked to an expense category, or uncategorized money
    /// out.
    #[must_use]
    pub fn is_expense_side(&self) -> bool {
        self.category_type == Some(CategoryType::Expense) || (self.category_id.is_none() && self.sign < 0)
    }

    /// Whether the rows are money set aside, seen from the account it is set aside in.
    #[must_use]
    pub fn is_set_aside_account_leg(&self) -> bool {
        self.category_type.is_some_and(CategoryType::is_set_aside)
            && self.account_type.is_some_and(AccountType::is_set_aside)
    }

    /// The cashflow side the live category belongs to before anything is netted: savings and
    /// investments leave the cashflow on the expense side, a transfer follows its direction,
    /// anything else is on neither.
    #[must_use]
    pub fn cashflow_side(&self) -> Option<CategoryType> {
        cashflow_side_of(self.category_type?, self.category_direction.unwrap_or_default())
    }

    /// What the groups add up to.
    pub fn total<'a>(aggregates: impl IntoIterator<Item = &'a Self>) -> i64 {
        aggregates.into_iter().map(|aggregate| aggregate.amount).sum()
    }
}

/// The groups of a window split into a period and the one compared with it.
pub struct Compared {
    pub current: Vec<CashflowAggregate>,
    pub previous: Vec<CashflowAggregate>,
}

/// What the transactions sharing a `key` in one account add up to, in the user's currency at the
/// owner's share. One key can come in several sums.
pub struct ConvertedSum<K> {
    pub key: K,
    /// `None` when the account was deleted.
    pub account_type: Option<AccountType>,
    pub amount: i64,
}

#[derive(FromRow)]
struct CashflowKey {
    bucket: Option<String>,
    category_id: Option<Uuid>,
    amount_sign: i64,
    is_estimate: i64,
}

struct Group<K> {
    key: K,
    rows: GroupedRows,
}

impl<K: FromRow> FromRow for Group<K> {
    fn from_row(row: &Row) -> laravel::Result<Self> {
        Ok(Self {
            key: K::from_row(row)?,
            rows: GroupedRows::from_row(row)?,
        })
    }
}

#[derive(FromRow)]
struct GroupedRows {
    account_id: Uuid,
    currency_code: Option<String>,
    row_date: Option<Date>,
    row_amount: Option<i64>,
    row_share: Option<Decimal>,
    amount_sum: i64,
    row_count: i64,
}

/// How the groups are split besides what the cashflow rules read.
enum Bucket {
    Unsplit,
    Month,
    Compared(Period, Period),
    /// Several periods, by their position.
    Periods(Vec<Period>),
}

/// [`CashflowAggregate::cashflow_side`] of a category's type and direction.
#[must_use]
pub fn cashflow_side_of(kind: CategoryType, direction: CategoryCashflowDirection) -> Option<CategoryType> {
    match (kind, direction) {
        (CategoryType::Income, _) | (CategoryType::Transfer, CategoryCashflowDirection::Inflow) => {
            Some(CategoryType::Income)
        }
        (CategoryType::Expense | CategoryType::Savings | CategoryType::Investment, _)
        | (CategoryType::Transfer, CategoryCashflowDirection::Outflow) => Some(CategoryType::Expense),
        _ => None,
    }
}

/// The groups of the `window` rows (an owner and a date range, at least), in the order their first
/// rows come in (`transaction_date`, `id`): `aggregate`. Rows counting towards totals only: not
/// deleted, and not what an archived account no longer contributes.
///
/// # Errors
///
/// Fails when the rows, their accounts and categories, or the rates can't be read.
pub async fn aggregate(window: Condition, currency: &str) -> laravel::Result<Vec<CashflowAggregate>> {
    Ok(groups(window, currency, Bucket::Unsplit, &[])
        .await?
        .into_iter()
        .map(|(_, aggregate)| aggregate)
        .collect())
}

/// The same groups, also split by calendar month, keyed by `Y-m`.
///
/// # Errors
///
/// Fails when the rows, their accounts and categories, or the rates can't be read.
pub async fn by_month(window: Condition, currency: &str) -> laravel::Result<HashMap<String, Vec<CashflowAggregate>>> {
    let mut months: HashMap<String, Vec<CashflowAggregate>> = HashMap::new();
    for (bucket, aggregate) in groups(window, currency, Bucket::Month, &[]).await? {
        months.entry(bucket.unwrap_or_default()).or_default().push(aggregate);
    }

    Ok(months)
}

/// The groups of the `window` rows falling in `period` or `previous`, which must not overlap, each
/// list in first-row order.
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
    compared_groups(window, currency, period, previous, &[]).await
}

/// As [`compared`], the onboarding estimates (the rows carrying one of `estimate_labels`) in groups
/// of their own: one read for figures that count them and figures that don't.
///
/// # Errors
///
/// Fails when the rows, their accounts and categories, or the rates can't be read.
pub async fn compared_telling_estimates(
    window: Condition,
    currency: &str,
    period: Period,
    previous: Period,
    estimate_labels: &[Uuid],
) -> laravel::Result<Compared> {
    compared_groups(window, currency, period, previous, estimate_labels).await
}

async fn compared_groups(
    window: Condition,
    currency: &str,
    period: Period,
    previous: Period,
    estimate_labels: &[Uuid],
) -> laravel::Result<Compared> {
    let mut compared = Compared {
        current: Vec::new(),
        previous: Vec::new(),
    };
    for (bucket, aggregate) in groups(window, currency, Bucket::Compared(period, previous), estimate_labels).await? {
        match bucket.as_deref() {
            Some("current") => compared.current.push(aggregate),
            Some("previous") => compared.previous.push(aggregate),
            _ => {}
        }
    }

    Ok(compared)
}

/// The groups of the `window` rows falling in each of the `periods`, which must not overlap: one
/// list per period, in their order, each in first-row order.
///
/// # Errors
///
/// Fails when the rows, their accounts and categories, or the rates can't be read.
pub async fn by_period(
    window: Condition,
    currency: &str,
    periods: &[Period],
) -> laravel::Result<Vec<Vec<CashflowAggregate>>> {
    let mut by_period: Vec<Vec<CashflowAggregate>> = periods.iter().map(|_| Vec::new()).collect();
    for (bucket, aggregate) in groups(window, currency, Bucket::Periods(periods.to_vec()), &[]).await? {
        let position = bucket.and_then(|position| position.parse::<usize>().ok());
        if let Some(period) = position.and_then(|position| by_period.get_mut(position)) {
            period.push(aggregate);
        }
    }

    Ok(by_period)
}

async fn groups(
    window: Condition,
    currency: &str,
    bucket: Bucket,
    estimate_labels: &[Uuid],
) -> laravel::Result<Vec<(Option<String>, CashflowAggregate)>> {
    let sums = converted_sums::<CashflowKey>(grouped_rows(window, bucket, estimate_labels), currency).await?;
    let categories = live_categories(&sums).await?;

    Ok(sums
        .into_iter()
        .map(|sum| {
            let category = sum.key.category_id.and_then(|id| categories.get(&id).copied());
            let aggregate = CashflowAggregate {
                category_id: sum.key.category_id,
                category_type: category.map(|(kind, _)| kind),
                category_direction: category.map(|(_, direction)| direction),
                account_type: sum.account_type,
                sign: sum.key.amount_sign,
                is_estimate: sum.key.is_estimate != 0,
                amount: sum.amount,
            };

            (sum.key.bucket, aggregate)
        })
        .collect())
}

/// Adds up the transactions of `query`, which joins their `accounts` and selects and groups by the
/// columns of `K`, in the query's order.
///
/// # Errors
///
/// Fails when the rows, their accounts or the rates can't be read.
pub async fn converted_sums<K: FromRow>(query: Builder, currency: &str) -> laravel::Result<Vec<ConvertedSum<K>>> {
    let groups: Vec<Group<K>> = query
        .add_select((
            "transactions.account_id",
            "transactions.currency_code",
            unless_exact("transactions.transaction_date", currency).alias("row_date"),
            unless_exact("transactions.amount", currency).alias("row_amount"),
            unless_exact("transactions.ownership_percentage", currency).alias("row_share"),
            db::raw!("cast(sum(transactions.amount) as signed)").alias("amount_sum"),
            db::raw!("count(*)").alias("row_count"),
        ))
        .group_by([
            "transactions.account_id",
            "transactions.currency_code",
            "row_date",
            "row_amount",
            "row_share",
        ])
        .get()
        .await?;
    let accounts = live_accounts(&groups).await?;

    let source = |rows: &GroupedRows| {
        source_currency(rows.currency_code.as_deref(), accounts.get(&rows.account_id), currency).to_owned()
    };
    let foreign_dates: Vec<Date> = groups
        .iter()
        .map(|group| &group.rows)
        .filter(|rows| rows.row_amount.is_some() && !source(rows).eq_ignore_ascii_case(currency))
        .filter_map(|rows| rows.row_date)
        .collect();
    let mut rates = ExchangeRates::default();
    if !foreign_dates.is_empty() {
        rates.preload(currency, &foreign_dates).await?;
    }

    let mut sums = Vec::with_capacity(groups.len());
    for Group { key, rows } in groups {
        let account = accounts.get(&rows.account_id);
        let amount = match (rows.row_amount, rows.row_date) {
            (Some(row_amount), Some(row_date)) => {
                let converted = rates.convert(&source(&rows), currency, row_amount, row_date).await?;
                let account_share = account.map(|account| account.ownership_percentage);
                OwnershipShare::effective(rows.row_share.as_ref(), account_share).of(converted) * rows.row_count
            }
            _ => rows.amount_sum,
        };
        sums.push(ConvertedSum {
            key,
            account_type: account.map(|account| account.r#type),
            amount,
        });
    }

    Ok(sums)
}

/// `column` for a row that can't be added up in SQL, null for an exact one. A row is exact as a sum
/// only when it is in the user's currency and the user owns all of it (its own share, else its
/// account's); compared as binary so `MySQL`'s collation can't call two different codes equal.
fn unless_exact(column: &'static str, currency: &str) -> Raw {
    let column = col(column);

    db::raw!(
        "case when coalesce(transactions.ownership_percentage, accounts.ownership_percentage, 100) < 100 \
         or cast(lower(coalesce(nullif(transactions.currency_code, ''), nullif(accounts.currency_code, ''), '')) as binary) \
         <> cast(lower({currency}) as binary) then {column} end"
    )
}

/// A period's cashflow summary alongside the one before it, in the user's currency: `{current,
/// previous}`, each `{income, expense, net, savings_rate, savings, investments}`.
///
/// # Errors
///
/// Fails when the rows or the rates can't be read.
pub async fn summary(user_id: Uuid, currency: &str, period: Period, previous: Period) -> laravel::Result<Value> {
    let window = Transaction::user_id.eq(user_id)
        & Transaction::transaction_date.between(previous.transaction_days().0, period.transaction_days().1);

    Ok(summary_of(&compared(window, currency, period, previous).await?))
}

/// [`summary`]'s answer for groups already read.
#[must_use]
pub fn summary_of(compared: &Compared) -> Value {
    json!({
        "current": summarize(&compared.current),
        "previous": summarize(&compared.previous),
    })
}

/// The same summary for each calendar month from `from`'s to `to`'s, keyed by `Y-m`, oldest first:
/// the owner's rows, or with `space_id` that space's, whoever recorded them.
///
/// # Errors
///
/// Fails when the rows or the rates can't be read.
pub async fn for_months(
    user_id: Uuid,
    space_id: Option<Uuid>,
    currency: &str,
    from: Date,
    to: Date,
) -> laravel::Result<Vec<(String, Value)>> {
    let owner = space_id.map_or_else(
        || Transaction::user_id.eq(user_id),
        |space| Transaction::space_id.eq(space),
    );
    let window = owner & Transaction::transaction_date.between(from.first_of_month(), to.last_of_month());
    let mut aggregates = by_month(window, currency).await?;

    Ok(month_starts(from, to)
        .map(|month| {
            let key = year_month(month);
            let summary = summarize(&aggregates.remove(&key).unwrap_or_default());
            (key, summary)
        })
        .collect())
}

/// The summary of the groups, income and expense unclamped, so a month of refunds reads negative.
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

/// The percentage of the income that was not spent, to one decimal and at most 100; the integer `0`
/// without income.
#[allow(clippy::cast_precision_loss, reason = "minor units fit an f64")]
fn savings_rate(income: i64, expense: i64) -> Value {
    if income <= 0 {
        return json!(0);
    }

    let rate = round_half_away_to((income - expense) as f64 / income as f64 * 100.0, 1);
    json_float(rate.min(MAX_SAVINGS_RATE))
}

fn grouped_rows(window: Condition, bucket: Bucket, estimate_labels: &[Uuid]) -> Builder {
    // Without a label to look for, no row's labels are read.
    let is_estimate = if estimate_labels.is_empty() {
        db::raw!("0")
    } else {
        let estimates = Transaction::labels_with_trashed.exists_where(Label::id.is_in(estimate_labels.to_vec()));
        db::raw!("{estimates}")
    };
    let bucket = match bucket {
        Bucket::Unsplit => db::raw!("null"),
        Bucket::Month => db::raw!("date_format(transactions.transaction_date, '%Y-%m')"),
        Bucket::Compared(period, previous) => {
            let (current_from, current_to) = period.transaction_days();
            let (previous_from, previous_to) = previous.transaction_days();
            db::raw!(
                "case when transactions.transaction_date between {current_from} and {current_to} then 'current' \
                 when transactions.transaction_date between {previous_from} and {previous_to} then 'previous' end"
            )
        }
        Bucket::Periods(periods) => {
            let cases: String = periods
                .iter()
                .enumerate()
                .map(|(position, period)| {
                    let (from, to) = period.transaction_days();
                    format!("when transactions.transaction_date between '{from}' and '{to}' then '{position}' ")
                })
                .collect();
            // Only dates and positions, never input.
            db::raw!(AssertSqlSafe(format!("case {cases}end")))
        }
    };

    db::table("transactions")
        .join("accounts", col("accounts.id").eq(col("transactions.account_id")))
        .filter(window & Transaction::not_deleted() & Transaction::without_archived_account_activity())
        .select((
            bucket.alias("bucket"),
            "transactions.category_id",
            db::raw!("case when transactions.category_id is null then sign(transactions.amount) else 0 end")
                .alias("amount_sign"),
            is_estimate.alias("is_estimate"),
        ))
        .group_by(["bucket", "transactions.category_id", "amount_sign", "is_estimate"])
        .order_by(db::raw!("min(concat(transactions.transaction_date, transactions.id))"))
}

async fn live_accounts<K>(groups: &[Group<K>]) -> laravel::Result<HashMap<Uuid, Account>> {
    let mut ids: Vec<Uuid> = groups.iter().map(|group| group.rows.account_id).collect();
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

async fn live_categories(
    sums: &[ConvertedSum<CashflowKey>],
) -> laravel::Result<HashMap<Uuid, (CategoryType, CategoryCashflowDirection)>> {
    let mut ids: Vec<Uuid> = sums.iter().filter_map(|sum| sum.key.category_id).collect();
    ids.sort_unstable();
    ids.dedup();

    Ok(Category::query()
        .filter(Category::id.is_in(ids) & Category::not_deleted())
        .get()
        .await?
        .into_iter()
        .map(|category| (category.id, (category.r#type, category.cashflow_direction)))
        .collect())
}
