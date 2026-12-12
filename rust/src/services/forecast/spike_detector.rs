//! `App\Services\Forecast\SpikeDetector` and `Data\SpikeCandidate`: the charges far above what
//! their parent category usually sees, which the forecast asks about.

use std::collections::HashMap;

use laravel::str::Uuid;
use laravel::time::civil::Date;

use crate::enums::CategoryType;
use crate::models::{Transaction, User};
use crate::services::forecast::calendar::{month_key, month_start};
use crate::services::forecast::{history, median_of};
use crate::support::money::php_round;

/// Months of history a category's usual spend is read from.
const BASELINE_MONTHS: i32 = 6;
/// Charges before this month a category needs for its usual spend to mean something.
const MIN_BASELINE_CHARGES: usize = 3;
const PERCENTILE: f64 = 0.95;
/// How many times its monthly median a charge must be.
const MEDIAN_MULTIPLE: i64 = 3;

/// A charge worth asking the user about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpikeCandidate {
    pub transaction_id: Uuid,
    pub account_id: Uuid,
    pub category_id: Uuid,
    pub currency_code: String,
    pub transaction_date: Date,
    pub amount: i64,
    pub category_p95: i64,
    pub category_monthly_median: i64,
}

/// The charges this month above the 95th percentile of their category's charges over the previous
/// six months, and above three times its monthly median (`detect()`). Income, transfers and
/// what a line or the user already answered for are left out.
///
/// # Errors
///
/// Fails when the history can't be read.
pub async fn detect(user: &User, space_id: Uuid, today: Option<Date>) -> laravel::Result<Vec<SpikeCandidate>> {
    let today = today.unwrap_or_else(|| user.local_today());
    let this_month = month_start(today, 0);
    let parents = history::parent_categories(user.id).await?;
    let charges = history::unplanned_transactions(user.id, space_id, month_start(today, -BASELINE_MONTHS), today)
        .await?
        .into_iter()
        .filter(|transaction| transaction.amount < 0 && transaction.category_type() == Some(CategoryType::Expense))
        .filter_map(|transaction| {
            let parent = *parents.get(&transaction.category_id?)?;

            Some((parent, transaction))
        });

    let mut order: Vec<(Uuid, String)> = Vec::new();
    let mut groups: HashMap<(Uuid, String), Vec<Transaction>> = HashMap::new();
    for (parent, transaction) in charges {
        let key = (parent, transaction.currency_code.to_uppercase());
        if !groups.contains_key(&key) {
            order.push(key.clone());
        }
        groups.entry(key).or_default().push(transaction);
    }

    let mut spikes = Vec::new();
    for key in order {
        let (baseline, recent): (Vec<_>, Vec<_>) = groups[&key]
            .iter()
            .partition(|transaction| transaction.transaction_date < this_month);
        spikes.extend(spikes_in(key.0, &baseline, &recent, today));
    }

    Ok(spikes)
}

fn spikes_in(
    category_id: Uuid,
    baseline: &[&Transaction],
    recent: &[&Transaction],
    today: Date,
) -> Vec<SpikeCandidate> {
    if baseline.len() < MIN_BASELINE_CHARGES {
        return Vec::new();
    }
    let p95 = percentile(baseline.iter().map(|transaction| spend(transaction)).collect());
    let median = monthly_median(baseline, today);

    recent
        .iter()
        .filter(|transaction| spend(transaction) > p95 && spend(transaction) > median * MEDIAN_MULTIPLE)
        .map(|transaction| SpikeCandidate {
            transaction_id: transaction.id,
            account_id: transaction.account_id,
            category_id,
            currency_code: transaction.currency_code.clone(),
            transaction_date: transaction.transaction_date,
            amount: spend(transaction),
            category_p95: p95,
            category_monthly_median: median,
        })
        .collect()
}

/// The median of what the category took in each of the months since its first charge.
fn monthly_median(baseline: &[&Transaction], today: Date) -> i64 {
    let first_month = month_key(baseline[0].transaction_date);
    let mut totals: HashMap<String, i64> = (-BASELINE_MONTHS..0)
        .map(|offset| month_key(month_start(today, offset)))
        .filter(|month| *month >= first_month)
        .map(|month| (month, 0))
        .collect();
    for transaction in baseline {
        *totals.entry(month_key(transaction.transaction_date)).or_insert(0) += spend(transaction);
    }

    median_of(totals.into_values().collect())
}

/// What the charge cost the user: the share of the account they own, positive.
fn spend(transaction: &Transaction) -> i64 {
    -transaction.owner_share_of(transaction.amount)
}

#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "PHP interpolates in floats, over a handful of charges"
)]
fn percentile(mut values: Vec<i64>) -> i64 {
    values.sort_unstable();
    let position = (values.len() - 1) as f64 * PERCENTILE;
    let (lower, upper) = (position.floor() as usize, position.ceil() as usize);

    php_round(values[lower] as f64 + (values[upper] - values[lower]) as f64 * (position - lower as f64)) as i64
}
