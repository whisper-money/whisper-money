//! `App\Services\Demo\DemoTransactionsProvider`: a year of transactions drawn from a dataset's
//! merchant templates, ending today, so every reset rolls the seeded accounts forward.

use laravel::time::ToSpan;
use laravel::time::civil::{Date, DateTime};
use serde::Serialize;

use crate::support::dates::add_months_overflowing;
use crate::support::mersenne_twister::MtRand;

/// How often a merchant charges.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Frequency {
    Weekly,
    Biweekly,
    Quarterly,
    Biannual,
    /// Small everyday spending: every few days, and not every time.
    Frequent,
    /// The same day every month.
    Monthly,
    /// Once, somewhere in the year.
    Yearly,
}

/// One merchant of a dataset: what it charges, how often, under which canonical (English)
/// category, and the account it is charged to when the dataset says so.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct Template {
    pub description: &'static str,
    pub amount_min: i64,
    pub amount_max: i64,
    pub category_name: &'static str,
    pub frequency: Frequency,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account: Option<&'static str>,
}

/// A template charged to whichever ledger account the seeder picks.
#[must_use]
pub const fn template(
    description: &'static str,
    amount_min: i64,
    amount_max: i64,
    category_name: &'static str,
    frequency: Frequency,
) -> Template {
    Template {
        description,
        amount_min,
        amount_max,
        category_name,
        frequency,
        account: None,
    }
}

impl Template {
    /// The account this merchant is actually charged to: without it a mortgage payment could land
    /// on a savings account.
    #[must_use]
    pub const fn charged_to(self, account: &'static str) -> Self {
        Self {
            account: Some(account),
            ..self
        }
    }
}

/// One generated transaction, before the seeder resolves its category and account.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GeneratedTransaction {
    pub description: &'static str,
    pub transaction_date: Date,
    pub amount: i64,
    pub category_name: &'static str,
    pub account_name: Option<&'static str>,
}

/// `getTransactions()`: every template's charges from a year before `now` through `now`, newest
/// first, drawing from `random` in PHP's order.
#[must_use]
pub fn transactions(templates: &[Template], now: DateTime, random: &mut MtRand) -> Vec<GeneratedTransaction> {
    // One `now`: a second one would put start + 12 months past the end, and every monthly
    // template would lose its occurrence in the month in progress.
    let start = now.saturating_sub(12.months());
    let mut transactions = Vec::new();
    for template in templates {
        for date in dates(template.frequency, start, now, random) {
            let amount = if template.amount_min == template.amount_max {
                template.amount_min
            } else {
                random.rand(template.amount_min, template.amount_max)
            };
            transactions.push(GeneratedTransaction {
                description: template.description,
                transaction_date: date,
                amount,
                category_name: template.category_name,
                account_name: template.account,
            });
        }
    }
    // Stable, as PHP's `usort()` is since 8.0: a day keeps its templates in order.
    transactions.sort_by_key(|transaction| std::cmp::Reverse(transaction.transaction_date));

    transactions
}

/// `generateDatesForFrequency()`: the days a template charges on, bounded by day rather than by
/// instant, since every generator adds a time of day and only the date is stored.
fn dates(frequency: Frequency, start: DateTime, end: DateTime, random: &mut MtRand) -> Vec<Date> {
    let moments = match frequency {
        Frequency::Weekly => recurring(start, end, Step::Weeks(1), 2, random),
        Frequency::Biweekly => recurring(start, end, Step::Weeks(2), 3, random),
        Frequency::Quarterly => recurring(start, end, Step::Months(3), 14, random),
        Frequency::Biannual => recurring(start, end, Step::Months(6), 20, random),
        Frequency::Frequent => frequent(start, end, random),
        Frequency::Monthly => monthly(start, end, random),
        Frequency::Yearly => {
            let months = random.rand(0, 11);
            let days = random.rand(0, 28);
            let date = add_months_overflowing(start.date(), i32::try_from(months).unwrap_or_default());
            vec![date.to_datetime(start.time()).saturating_add(days.days())]
        }
    };

    moments
        .into_iter()
        .map(DateTime::date)
        .filter(|date| (start.date()..=end.date()).contains(date))
        .collect()
}

enum Step {
    Weeks(i64),
    Months(i64),
}

/// One charge per step, jittered so a weekly shop does not always land on the same weekday.
fn recurring(start: DateTime, end: DateTime, step: Step, jitter: i64, random: &mut MtRand) -> Vec<DateTime> {
    let mut moments = Vec::new();
    let mut current = start;
    while current <= end {
        let days = random.rand(0, jitter);
        let hours = random.rand(8, 20);
        moments.push(current.saturating_add(days.days()).saturating_add(hours.hours()));
        current = match step {
            Step::Weeks(weeks) => current.saturating_add(weeks.weeks()),
            Step::Months(months) => current.saturating_add(months.months()),
        };
    }

    moments
}

/// A coffee or a bakery run every two to four days, four times out of ten.
fn frequent(start: DateTime, end: DateTime, random: &mut MtRand) -> Vec<DateTime> {
    let mut moments = Vec::new();
    let mut current = start;
    while current <= end {
        if random.rand(1, 100) <= 40 {
            moments.push(current.saturating_add(random.rand(8, 20).hours()));
        }
        current = current.saturating_add(random.rand(2, 4).days());
    }

    moments
}

/// The same day every month, capped at today's so the month in progress already shows every
/// recurring line.
fn monthly(start: DateTime, end: DateTime, random: &mut MtRand) -> Vec<DateTime> {
    let day_of_month = random.rand(1, i64::from(end.day()).clamp(1, 28));
    let mut moments = Vec::new();
    let mut current = start;
    while current <= end {
        let day = day_of_month.min(i64::from(current.date().days_in_month()));
        let date = current
            .date()
            .with()
            .day(i8::try_from(day).unwrap_or(1))
            .build()
            .unwrap_or(current.date());
        moments.push(
            date.to_datetime(current.time())
                .saturating_add(random.rand(8, 20).hours()),
        );
        current = current.saturating_add(1.month());
    }

    moments
}
