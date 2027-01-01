//! The system dashboard's cards: what each deferred prop holds.

use std::collections::HashMap;

use laravel::db::{self, FromRow};
use laravel::str::Uuid;
use laravel::time::ToSpan;
use laravel::time::civil::Date;
use serde_json::{Value, json};
use tokio::sync::OnceCell;

use crate::enums::LabelSource;
use crate::models::concerns::SoftDeletes;
use crate::models::{Account, Label, Transaction, User};
use crate::services::cashflow_aggregate::Compared;
use crate::services::credit_cards::CreditCardStatements;
use crate::services::period::Period;
use crate::services::{account_metrics, cashflow_aggregate, category_spending, onboarding_summary};
use crate::support::dates::add_months_overflowing;

pub mod custom;
pub mod setup;
pub mod widgets;

/// The owner's current month and the one before, added up once for the cards of a request that are
/// written from them, by whichever asks first.
#[derive(Default)]
pub struct MonthCashflow(OnceCell<Compared>);

impl MonthCashflow {
    async fn of(&self, user: &User) -> laravel::Result<&Compared> {
        self.0
            .get_or_try_init(async || {
                let period = current_month(user);
                let previous = period.previous();
                let window = Transaction::user_id.eq(user.id)
                    & Transaction::transaction_date.between(previous.transaction_days().0, period.transaction_days().1);
                // Deleted ones too: a row stays an estimate after its label is deleted.
                let estimate_labels = Label::query()
                    .filter(Label::user_id.eq(user.id) & Label::source.eq(LabelSource::Estimate))
                    .pluck(Label::id)
                    .await?;

                cashflow_aggregate::compared_telling_estimates(
                    window,
                    &user.currency_code,
                    period,
                    previous,
                    &estimate_labels,
                )
                .await
            })
            .await
    }
}

/// The cashflow of the owner's current month against the previous one.
///
/// # Errors
///
/// Fails when the database can't be read.
pub async fn cashflow_summary(user: &User, month: &MonthCashflow) -> laravel::Result<Value> {
    Ok(cashflow_aggregate::summary_of(month.of(user).await?))
}

#[derive(FromRow)]
struct FirstDay {
    account_id: Uuid,
    first_day: Option<Date>,
}

/// The last twelve months up to the owner's own current month, a month an account has no figure
/// for reading null, with since when each account's balance is known (`tracked_since`) and since
/// when one was recorded (`balance_since`).
///
/// # Errors
///
/// Fails when the database can't be read.
pub async fn net_worth_evolution(user: &User) -> laravel::Result<Value> {
    let today = user.local_today();
    let accounts = Account::query()
        .filter(Account::user_id.eq(user.id) & Account::not_deleted())
        .with((Account::bank, Account::real_estate_detail))
        .order_by(Account::position)
        .order_by(Account::name)
        .get()
        .await?;
    let (mut evolution, lookup) = account_metrics::net_worth_evolution_with_lookup(
        &user.currency_code,
        &accounts,
        Period::new(add_months_overflowing(today, -12), today),
        today,
        true,
    )
    .await?;

    let mut first_balances: HashMap<Uuid, Date> = HashMap::new();
    let mut without_balance = Vec::new();
    for account in &accounts {
        match lookup.first_balance_day(account.id) {
            Some(day) => _ = first_balances.insert(account.id, day),
            None => without_balance.push(account.id),
        }
    }
    first_balances.extend(first_balance_days(without_balance).await?);
    let first_movements = match first_balances.values().max() {
        Some(latest) => first_movement_days_before(user, *latest).await?,
        None => HashMap::new(),
    };
    if let Some(configs) = evolution["accounts"].as_object_mut() {
        for (id, config) in configs.iter_mut() {
            let id = Uuid::parse_str(id).ok();
            let balance_since = id.and_then(|id| first_balances.get(&id).copied());
            let movement_since = id.and_then(|id| first_movements.get(&id).copied());
            let tracked_since =
                balance_since.map(|balance| movement_since.map_or(balance, |movement| movement.min(balance)));
            config["balance_since"] = json!(balance_since.map(|day| day.to_string()));
            config["tracked_since"] = json!(tracked_since.map(|day| day.to_string()));
        }
    }

    Ok(evolution)
}

/// The day of each account's first balance: for the ones whose balances all come after today.
async fn first_balance_days(account_ids: Vec<Uuid>) -> laravel::Result<HashMap<Uuid, Date>> {
    if account_ids.is_empty() {
        return Ok(HashMap::new());
    }

    let rows = db::table("account_balances")
        .filter(db::col("account_id").is_in(account_ids))
        .select(("account_id", db::col("balance_date").min().alias("first_day")))
        .group_by(["account_id"])
        .get::<FirstDay>()
        .await?;

    Ok(by_account(rows))
}

/// The day of each account's first movement, when it comes before `day`. A movement belongs to its
/// account's owner, and no index serves an account's movements by date, while one does a user's.
async fn first_movement_days_before(user: &User, day: Date) -> laravel::Result<HashMap<Uuid, Date>> {
    let rows = db::table("transactions")
        .filter(Transaction::user_id.eq(user.id) & Transaction::not_deleted() & Transaction::transaction_date.lt(day))
        .select(("account_id", db::col("transaction_date").min().alias("first_day")))
        .group_by(["account_id"])
        .get::<FirstDay>()
        .await?;

    Ok(by_account(rows))
}

fn by_account(rows: Vec<FirstDay>) -> HashMap<Uuid, Date> {
    rows.into_iter()
        .filter_map(|row| Some((row.account_id, row.first_day?)))
        .collect()
}

/// Where the owner's current month went, by the cashflow card's rules, against the month before.
///
/// # Errors
///
/// Fails when the database can't be read.
pub async fn top_categories(user: &User, month: &MonthCashflow) -> laravel::Result<Value> {
    let period = current_month(user);
    let spending = category_spending::ranked_expense(user, month.of(user).await?, None).await?;

    let mut window = date_strings(period);
    window["through"] = json!(user.local_today().to_string());

    Ok(json!({
        "period": window,
        "total": spending.total,
        "categories": spending.categories,
        "uncategorized": {
            "amount": spending.uncategorized,
            "count": category_spending::uncategorized_expense_count(user, period).await?,
        },
        "leaves_out_estimates": category_spending::has_estimates(user, period).await?,
    }))
}

/// The catch-all budget's period in progress: the limit, what the budget itself counts as spent,
/// and the whole days left after today on the owner's clock.
///
/// # Errors
///
/// Fails when the database can't be read.
pub async fn spending_limit(user: &User) -> laravel::Result<Option<Value>> {
    let Some(mut budget) = onboarding_summary::catch_all(user).await? else {
        return Ok(None);
    };
    let Some(period) = budget.current_period().await? else {
        return Ok(None);
    };
    let spent: Option<i64> = db::table("budget_transactions")
        .filter(db::col("budget_period_id").eq(period.id))
        .value(db::raw!("cast(sum(amount) as signed)"))
        .await?;

    Ok(Some(json!({
        "budget_id": period.budget_id,
        "allocated": period.allocated_amount,
        "spent": spent.unwrap_or(0),
        "days_left": (period.end_date - user.local_today()).get_days(),
    })))
}

/// What is in use of each live credit card, keyed by account id.
///
/// # Errors
///
/// Fails when the database can't be read.
pub async fn credit_card_usage(user: &User) -> laravel::Result<Value> {
    let usage = CreditCardStatements::default().live_usage_for(user).await?;
    if usage.is_empty() {
        return Ok(json!([]));
    }

    Ok(Value::Object(
        usage
            .into_iter()
            .map(|(account, usage)| Ok((account.id.to_string(), serde_json::to_value(usage)?)))
            .collect::<laravel::Result<_>>()?,
    ))
}

/// The owner's current month, read on their own clock.
pub fn current_month(user: &User) -> Period {
    let today = user.local_today();
    Period::new(today.first_of_month(), today.last_of_month())
}

/// The 30 days ending on the owner's today, both ends included.
pub fn last_thirty_days(user: &User) -> Period {
    let today = user.local_today();
    Period::new(today.saturating_sub(29.days()), today)
}

/// The period's first and last days.
pub fn date_strings(period: Period) -> Value {
    json!({ "from": period.from.date().to_string(), "to": period.to.date().to_string() })
}
