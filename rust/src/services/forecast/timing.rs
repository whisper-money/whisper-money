//! `App\Services\Forecast\EstimateTiming`: when in the month an estimate lands, learnt from the
//! months its median is taken over. Income comes as one lump on its usual day (the median of each
//! month's payday, the day most of that month's income came in); spend follows its day profile,
//! integer weights adding up to `PROFILE_TOTAL`, or is spread evenly with too little history.

use std::collections::BTreeMap;

/// What moved on each day of a month, in the order the days were first seen: PHP's array of a
/// month's days, whose order breaks ties.
pub type DayAmounts = Vec<(i8, i64)>;

/// What a month's days add up to.
pub fn total(days: &DayAmounts) -> i64 {
    days.iter().map(|(_, amount)| amount).sum()
}

/// Amounts by `Y-m` month, then day of the month.
pub type ByMonthAndDay = BTreeMap<String, DayAmounts>;

const PROFILE_TOTAL: i64 = 10_000;
const MIN_PROFILE_MONTHS: usize = 2;
const DAYS: usize = 31;

/// Adds `amount` to `day`, appending the day when it is new.
pub fn add(days: &mut DayAmounts, day: i8, amount: i64) {
    match days.iter_mut().find(|(seen, _)| *seen == day) {
        Some((_, total)) => *total += amount,
        None => days.push((day, amount)),
    }
}

/// The usual payday: the median of each counted month's heaviest day (the first such day on a
/// tie), the two middle ones averaged down; `None` when no month brought anything in.
#[must_use]
pub fn income_day(by_month_and_day: &ByMonthAndDay, past_months: &[String]) -> Option<i64> {
    let mut paydays: Vec<i64> = past_months
        .iter()
        .filter_map(|month| {
            let days = by_month_and_day.get(month)?;
            let max = days
                .iter()
                .filter(|(_, amount)| *amount > 0)
                .map(|(_, amount)| *amount)
                .max()?;
            days.iter()
                .find(|(_, amount)| *amount == max)
                .map(|(day, _)| i64::from(*day))
        })
        .collect();
    if paydays.is_empty() {
        return None;
    }

    paydays.sort_unstable();
    let middle = paydays.len() / 2;

    Some(if paydays.len() % 2 == 1 {
        paydays[middle]
    } else {
        (paydays[middle - 1] + paydays[middle]) / 2
    })
}

/// One weight per day of the month (the 1st first), or `None` to spread evenly: under
/// `MIN_PROFILE_MONTHS` counted months, or with nothing spent.
#[must_use]
pub fn expense_profile(by_month_and_day: &ByMonthAndDay, past_months: &[String]) -> Option<Vec<i64>> {
    if past_months.len() < MIN_PROFILE_MONTHS {
        return None;
    }

    let mut by_day = [0_i64; DAYS];
    for days in past_months.iter().filter_map(|month| by_month_and_day.get(month)) {
        for (day, amount) in days {
            by_day[usize::try_from(*day - 1).expect("a day of the month")] += amount;
        }
    }
    let by_day = by_day.map(|amount| amount.max(0));
    let total: i64 = by_day.iter().sum();

    (total > 0).then(|| normalised(&by_day, total))
}

/// The amounts as weights adding up to `PROFILE_TOTAL`: each floored, what the flooring loses
/// going to the heaviest day (the first one on a tie).
fn normalised(by_day: &[i64; DAYS], total: i64) -> Vec<i64> {
    let mut weights: Vec<i64> = by_day.iter().map(|amount| amount * PROFILE_TOTAL / total).collect();
    let max = by_day.iter().max().copied().unwrap_or(0);
    let heaviest = by_day.iter().position(|amount| *amount == max).unwrap_or(0);
    weights[heaviest] += PROFILE_TOTAL - weights.iter().sum::<i64>();

    weights
}
