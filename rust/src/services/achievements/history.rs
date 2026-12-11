//! `App\Services\Achievements\History` and `HistoryBuilder`: everything about one user's past
//! the medals are read from, loaded once.
//!
//! The whole past on every sweep, rather than the months since the last one: a user who imports
//! three years of statements today changes what happened in 2023. As far back as it can be
//! valued, that is: a reader holding a foreign currency is read from `achievements.rates_from` on.

use std::collections::BTreeMap;

use laravel::db::{self, FromRow};
use laravel::str::Uuid;
use laravel::time::civil::{Date, DateTime, date};
use laravel::time::{Timestamp, ToSpan, tz};
use serde_json::Value;

use super::catalog;
use crate::config::achievements::Achievements;
use crate::enums::AccountType;
use crate::models::concerns::SoftDeletes;
use crate::models::{Account, AutomationRule, BankingConnection, Budget, SavingsGoal, Transaction, User};
use crate::services::balance_lookup::BalanceLookup;
use crate::services::cashflow_aggregate;
use crate::services::currency_api::rate_of;
use crate::services::exchange_rates::ExchangeRates;
use crate::services::net_worth;
use crate::support::dates::{end_of_day, year_month};

/// One month of cashflow, as `CashflowSummaryService::forMonths` sums it.
#[derive(Clone, Copy, Debug, Default)]
pub struct Month {
    pub expense: i64,
    pub net: i64,
    pub savings_rate: f64,
    pub savings: i64,
    pub investments: i64,
}

/// The one-off milestones, each as the `Y-m` it happened.
#[derive(Clone, Debug, Default)]
pub struct Events {
    pub first_bank: Option<String>,
    pub three_accounts: Option<String>,
    pub first_rule: Option<String>,
    pub first_budget: Option<String>,
    pub goal_reached: Option<String>,
    pub loan_paid_off: Option<String>,
}

/// Series keyed by `Y-m` in ascending order over the same span: the month of the first
/// transaction through the last closed month. Money is in the minor units of `currency`.
#[derive(Clone, Debug, Default)]
pub struct History {
    pub currency: String,
    pub months: BTreeMap<String, Month>,
    pub net_worth: BTreeMap<String, i64>,
    pub liquid: BTreeMap<String, i64>,
    pub transactions: BTreeMap<String, i64>,
    pub uncategorized: BTreeMap<String, i64>,
    pub events: Events,
    pub goal_reached_amount: Option<i64>,
}

impl History {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.months.is_empty()
    }

    /// One figure per month, in order (`series()`).
    pub fn series<T>(&self, figure: impl Fn(&Month) -> T) -> Vec<(String, T)> {
        self.months
            .iter()
            .map(|(month, figures)| (month.clone(), figure(figures)))
            .collect()
    }

    #[must_use]
    pub fn month_keys(&self) -> Vec<String> {
        self.months.keys().cloned().collect()
    }
}

/// Reads one user's whole past (`HistoryBuilder::for`).
///
/// # Errors
///
/// Fails when the data can't be read, or when a month's money can't all be converted: a medal is
/// never revoked, so a missing rate records nothing today rather than the wrong month forever.
pub async fn build(user: &User) -> laravel::Result<History> {
    let currency = catalog::currency_for(&user.currency_code).to_owned();
    let accounts = Account::query()
        .filter(Account::user_id.eq(user.id) & Account::not_deleted())
        .get()
        .await?;
    let first = first_convertible_month(user, &accounts, &currency).await?;
    let last = laravel::now().date().first_of_month().saturating_sub(1.month());

    let Some(first) = first.filter(|first| *first <= last) else {
        return Ok(History {
            currency,
            ..History::default()
        });
    };

    let ids: Vec<Uuid> = accounts.iter().map(|account| account.id).collect();
    let lookup = BalanceLookup::for_accounts(&ids, first, last.last_of_month()).await?;
    let months = months_of(user, &currency, first, last).await?;
    let keys: Vec<String> = months.keys().cloned().collect();
    let counts = transaction_counts(user, first, last).await?;
    let goal = goal_reached(user).await?;
    let mut rates = ExchangeRates::default();

    ensure_rates(&accounts, &currency, &keys, &mut rates).await?;

    let excluded = net_worth::excluded_types_for(user).await?;
    let liquid_accounts: Vec<Account> = accounts
        .iter()
        .filter(|account| matches!(account.r#type, AccountType::Checking | AccountType::Savings))
        .cloned()
        .collect();
    let (mut net_worth_series, mut liquid) = (BTreeMap::new(), BTreeMap::new());
    for month in &keys {
        let at = end_of(month);
        let total = net_worth::total_at(&accounts, &lookup, at, &currency, &excluded, &mut rates).await?;
        net_worth_series.insert(month.clone(), total);
    }
    for month in &keys {
        let at = end_of(month);
        let total = net_worth::total_at(&liquid_accounts, &lookup, at, &currency, &[], &mut rates).await?;
        liquid.insert(month.clone(), total);
    }

    let column = |pick: fn(&Counts) -> i64| -> BTreeMap<String, i64> {
        keys.iter()
            .map(|month| (month.clone(), counts.get(month).map_or(0, pick)))
            .collect()
    };

    Ok(History {
        transactions: column(|counts| counts.total),
        uncategorized: column(|counts| counts.uncategorized),
        events: events(
            user,
            &accounts,
            &lookup,
            &keys,
            goal.as_ref().map(|(month, _)| month.clone()),
        )
        .await?,
        goal_reached_amount: goal.map(|(_, amount)| amount),
        currency,
        months,
        net_worth: net_worth_series,
        liquid,
    })
}

async fn months_of(user: &User, currency: &str, first: Date, last: Date) -> laravel::Result<BTreeMap<String, Month>> {
    let summaries = cashflow_aggregate::for_months(user.id, None, currency, first, last.last_of_month()).await?;
    let integer = |summary: &Value, key: &str| summary[key].as_i64().unwrap_or(0);

    Ok(summaries
        .into_iter()
        .map(|(month, summary)| {
            let figures = Month {
                expense: integer(&summary, "expense"),
                net: integer(&summary, "net"),
                savings_rate: summary["savings_rate"].as_f64().unwrap_or(0.0),
                savings: integer(&summary, "savings"),
                investments: integer(&summary, "investments"),
            };
            (month, figures)
        })
        .collect())
}

/// The first month whose money can be valued: the first transaction's, unless the reader holds a
/// foreign currency and that predates `achievements.rates_from` (`firstConvertibleMonth`).
async fn first_convertible_month(user: &User, accounts: &[Account], currency: &str) -> laravel::Result<Option<Date>> {
    let first: Option<Date> = Transaction::query()
        .filter(Transaction::user_id.eq(user.id) & Transaction::not_deleted())
        .min(Transaction::transaction_date)
        .await?;
    let Some(first) = first.map(Date::first_of_month) else {
        return Ok(None);
    };
    if foreign_currencies(accounts, currency).is_empty() {
        return Ok(Some(first));
    }

    let from = Achievements::current().await?.rates_from;
    let floor = Date::strptime("%Y-%m-%d", format!("{from}-01"))?;

    Ok(Some(first.max(floor)))
}

/// The currencies the reader keeps money in besides the one they are measured in, lowercased.
fn foreign_currencies(accounts: &[Account], currency: &str) -> Vec<String> {
    let mut codes: Vec<String> = Vec::new();
    for code in accounts.iter().map(|account| account.currency_code.to_lowercase()) {
        if code != currency.to_lowercase() && !codes.contains(&code) {
            codes.push(code);
        }
    }
    codes
}

/// Refuses a history whose money can't all be converted at every month end (`ensureRates`).
async fn ensure_rates(
    accounts: &[Account],
    currency: &str,
    months: &[String],
    rates: &mut ExchangeRates,
) -> laravel::Result<()> {
    let foreign = foreign_currencies(accounts, currency);
    if foreign.is_empty() {
        return Ok(());
    }

    let dates: Vec<Date> = months.iter().map(|month| end_of(month).date()).collect();
    rates.preload(currency, &dates).await?;

    for date in dates {
        let day = rates.rates(currency, date).await?;
        let missing: Vec<&str> = foreign
            .iter()
            .filter(|code| rate_of(day, code).is_none_or(|rate| rate == 0.0))
            .map(String::as_str)
            .collect();

        if !missing.is_empty() {
            return Err(laravel::Error::msg(format!(
                "No exchange rate for {} against {currency} on {date}.",
                missing.join(", ")
            )));
        }
    }

    Ok(())
}

/// One month of [`monthly_counts`].
#[derive(FromRow)]
pub(super) struct Counts {
    pub period: String,
    pub total: i64,
    pub uncategorized: i64,
}

/// Transactions recorded per month and how many were left without a category
/// (`transactionCounts`, and `Standing::closedMonths` when `first` is `None`).
pub(super) async fn monthly_counts(user: &User, first: Option<Date>, before: Date) -> laravel::Result<Vec<Counts>> {
    let mut window = Transaction::user_id.eq(user.id) & Transaction::not_deleted();
    if let Some(first) = first {
        window &= Transaction::transaction_date.ge(first);
    }
    window &= Transaction::transaction_date.lt(before);

    db::table("transactions")
        .filter(window)
        .select((
            db::raw!("date_format(transaction_date, '%Y-%m')").alias("period"),
            db::raw!("count(*)").alias("total"),
            db::raw!("cast(sum(case when category_id is null then 1 else 0 end) as signed)").alias("uncategorized"),
        ))
        .group_by(["period"])
        .get()
        .await
}

async fn transaction_counts(user: &User, first: Date, last: Date) -> laravel::Result<BTreeMap<String, Counts>> {
    let before = last.last_of_month().tomorrow()?;

    Ok(monthly_counts(user, Some(first), before)
        .await?
        .into_iter()
        .map(|counts| (counts.period.clone(), counts))
        .collect())
}

async fn events(
    user: &User,
    accounts: &[Account],
    lookup: &BalanceLookup,
    months: &[String],
    goal_reached: Option<String>,
) -> laravel::Result<Events> {
    let first_bank: Option<Timestamp> = BankingConnection::query()
        .filter(BankingConnection::user_id.eq(user.id) & BankingConnection::not_deleted())
        .min(BankingConnection::created_at)
        .await?;
    let third_account: Option<Timestamp> = Account::query()
        .filter(Account::user_id.eq(user.id) & Account::not_deleted() & Account::banking_connection_id.is_not_null())
        .order_by(Account::created_at)
        .offset(2)
        .value(Account::created_at)
        .await?
        .flatten();
    let first_rule: Option<Timestamp> = AutomationRule::query()
        .filter(AutomationRule::user_id.eq(user.id) & AutomationRule::not_deleted())
        .min(AutomationRule::created_at)
        .await?;
    let first_budget: Option<Timestamp> = Budget::query()
        .filter(Budget::user_id.eq(user.id) & Budget::not_deleted())
        .min(Budget::created_at)
        .await?;

    Ok(Events {
        first_bank: first_bank.map(month_of),
        three_accounts: third_account.map(month_of),
        first_rule: first_rule.map(month_of),
        first_budget: first_budget.map(month_of),
        goal_reached,
        loan_paid_off: loan_paid_off(accounts, lookup, months),
    })
}

/// The first one-off goal to reach its target: the month it was measured at, and its target
/// (`goalReached`).
async fn goal_reached(user: &User) -> laravel::Result<Option<(String, i64)>> {
    let goals = SavingsGoal::query()
        .filter(SavingsGoal::user_id.eq(user.id) & SavingsGoal::not_deleted() & SavingsGoal::one_off())
        .order_by(SavingsGoal::created_at)
        .get()
        .await?;

    for goal in goals {
        if goal.target_amount > 0 && goal.saved_amount_in_cents().await? >= goal.target_amount {
            return Ok(Some((month_of(goal.measured_at()), goal.target_amount)));
        }
    }

    Ok(None)
}

/// The month a loan first reached zero having owed something before, the earliest across loans
/// (`loanPaidOff`).
fn loan_paid_off(accounts: &[Account], lookup: &BalanceLookup, months: &[String]) -> Option<String> {
    accounts
        .iter()
        .filter(|account| account.r#type == AccountType::Loan)
        .filter_map(|loan| {
            let mut owed = false;
            for month in months {
                if lookup.balance_at(loan.id, end_of(month).date()) != 0 {
                    owed = true;
                } else if owed {
                    return Some(month.clone());
                }
            }
            None
        })
        .min()
}

fn month_of(at: Timestamp) -> String {
    at.to_zoned_datetime(tz::TimeZone::UTC).strftime("%Y-%m").to_string()
}

/// The last microsecond of a `Y-m` month (`endOf`).
pub(super) fn end_of(month: &str) -> DateTime {
    let year: i16 = month[..4].parse().unwrap_or(1970);
    let month: i8 = month[5..7].parse().unwrap_or(1);

    end_of_day(date(year, month, 1).last_of_month())
}

/// `Y-m` of a day.
pub(super) fn key_of(day: Date) -> String {
    year_month(day)
}
