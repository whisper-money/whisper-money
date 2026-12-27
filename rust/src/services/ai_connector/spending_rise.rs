//! `App\Services\AiConnector\SpendingRise`: the top-level expense category that rose most this month,
//! up to the user's today, against the same days of last month, with its last six months.
//!
//! A rise is only told when it is clear. All of:
//!
//! - at least a week into the month, so one early bill is not a trend;
//! - every account with movements has some from before last month, so one added or imported halfway
//!   through it is not read as a rise;
//! - something spent on the category in the same days of last month;
//! - at least 20 % more than then;
//! - at least 20 units of the user's currency more;
//! - at least 3 % of everything categorized in those days, which keeps the floor meaningful in
//!   currencies where 20 units is small change;
//! - more than what was left uncategorized in those days, so that having sorted more movements since is
//!   not read as spending more.
//!
//! Amounts are in the user's currency by the dashboard's own rules
//! ([`category_spending::top_level_expense`]). Movements dated after today are left out of this month's
//! figures.

use laravel::db;
use laravel::str::Uuid;
use laravel::time::ToSpan;
use laravel::time::civil::Date;
use serde_json::{Value, json};

use crate::models::concerns::SoftDeletes;
use crate::models::{Category, Transaction, User};
use crate::services::category_spending::{self, TopLevelExpense};
use crate::services::period::Period;
use crate::support::dates::{add_months_overflowing, month_starts, year_month};
use crate::support::money::to_minor;

/// How many months the finding shows, the current one included.
const MONTHS: usize = 6;

const MIN_DAYS_INTO_MONTH: i8 = 7;
const MIN_RISE_PERCENT: i128 = 20;
const MIN_RISE_MAJOR_UNITS: f64 = 20.0;
const MIN_SHARE_PERCENT: i128 = 3;

/// Where [`periods`] puts the two halves of last month and the current one, after the four months
/// before them.
const LAST_SAME_DAYS: usize = 4;
const LAST_REST: usize = 5;
const CURRENT: usize = 6;

/// `{category, currency_code, rise, months, highest_since}`, or `None` when no rise is clear.
/// `highest_since` is the month the current one is the highest since, or null when that would not be
/// saying much ([`highest_since`]).
///
/// # Errors
///
/// Fails when the movements, the categories or the rates can't be read.
pub async fn for_user(user: &User) -> laravel::Result<Option<Value>> {
    let today = user.local_today();
    if today.day() < MIN_DAYS_INTO_MONTH || !every_account_predates_last_month(user, today).await? {
        return Ok(None);
    }

    let periods = periods(today);
    let spent = category_spending::top_level_expense(user, &periods).await?;
    let Some((category_id, rise)) = clearest_rise(&spent, &user.currency_code) else {
        return Ok(None);
    };

    let category = Category::find_or_fail(category_id).await?;
    let amounts = by_month(&spent.categories[&category_id]);
    let months: Vec<(String, i64)> = month_starts(periods[0].from.date(), today)
        .map(year_month)
        .zip(amounts)
        .collect();

    Ok(Some(json!({
        "category": { "name": category.name, "color": category.color },
        "currency_code": user.currency_code,
        "rise": rise,
        "months": months
            .iter()
            .map(|(month, amount)| json!({ "month": month, "amount": amount }))
            .collect::<Vec<_>>(),
        "highest_since": highest_since(amounts, by_month(&spent.uncategorized)).map(|index| &months[index].0),
    })))
}

async fn every_account_predates_last_month(user: &User, today: Date) -> laravel::Result<bool> {
    let last_month = months_ago(today, 1);
    let first_days: Vec<Date> = db::table("transactions")
        .filter(Transaction::user_id.eq(user.id) & Transaction::not_deleted() & Transaction::without_estimates())
        .group_by(["account_id"])
        .pluck(db::raw!("min(transaction_date)"))
        .await?;

    Ok(!first_days.is_empty() && first_days.iter().all(|day| *day < last_month))
}

/// The six months, oldest first. Last month comes in two, so the same days can be compared and the
/// whole month still drawn. When this month is further along than last month was long, its same days
/// are all of it.
fn periods(today: Date) -> [Period; 7] {
    let whole = |ago: i32| {
        let month = months_ago(today, ago);
        Period::new(month, month.last_of_month())
    };
    let last_month = months_ago(today, 1);
    let days = today.day().min(last_month.days_in_month());
    let same_day = last_month.saturating_add((days - 1).days());

    [
        whole(5),
        whole(4),
        whole(3),
        whole(2),
        Period::new(last_month, same_day),
        Period::new(same_day.saturating_add(1.day()), last_month.last_of_month()),
        Period::new(today.first_of_month(), today),
    ]
}

/// The category with the largest clear rise and how much it is, ties going to the first by id.
fn clearest_rise(spent: &TopLevelExpense, currency: &str) -> Option<(Uuid, i64)> {
    let before = |amounts: &[i64]| amounts[LAST_SAME_DAYS].max(0);
    let categorized: i128 = spent
        .categories
        .values()
        .map(|amounts| i128::from(before(amounts)))
        .sum();
    let floor = to_minor(MIN_RISE_MAJOR_UNITS, currency).max(spent.uncategorized[LAST_SAME_DAYS] + 1);

    let mut clearest = None;
    for (id, amounts) in &spent.categories {
        let before = before(amounts);
        let rise = amounts[CURRENT] - before;
        let hundredfold = i128::from(rise) * 100;
        let is_clear = before > 0
            && rise >= floor
            && hundredfold >= categorized * MIN_SHARE_PERCENT
            && hundredfold >= i128::from(before) * MIN_RISE_PERCENT;

        if is_clear && clearest.is_none_or(|(_, largest)| rise > largest) {
            clearest = Some((*id, rise));
        }
    }

    clearest
}

/// The amounts of [`periods`] as the six months they cover.
fn by_month(amounts: &[i64]) -> [i64; MONTHS] {
    [
        amounts[0],
        amounts[1],
        amounts[2],
        amounts[3],
        amounts[LAST_SAME_DAYS] + amounts[LAST_REST],
        amounts[CURRENT],
    ]
}

/// The latest month that reached the current one's figure or, when none did, the first of the six with
/// any spending: every month after it was lower. What a month left uncategorized counts as if it were
/// all this category's. `None` when that is last month, which says nothing.
fn highest_since(months: [i64; MONTHS], uncategorized: [i64; MONTHS]) -> Option<usize> {
    let [earlier @ .., current] = months;
    let last_month = earlier.len() - 1;

    (0..earlier.len())
        .rfind(|&index| current <= earlier[index] + uncategorized[index])
        .or_else(|| earlier.iter().position(|amount| *amount > 0))
        .filter(|index| *index != last_month)
}

fn months_ago(today: Date, months: i32) -> Date {
    add_months_overflowing(today.first_of_month(), -months)
}
