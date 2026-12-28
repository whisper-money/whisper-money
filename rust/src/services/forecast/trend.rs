//! `App\Services\Forecast\BalanceTrendFitter` and `Data\BalanceTrend`: the straight line an
//! account's month-end balances drew, for an account the forecast has balances for but no
//! movements. The slope is worked out in integers and rounded half away from zero; the band is the
//! population standard deviation of the residuals, rounded the same way.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::support::money::round_half_away;

/// The line's slope and band, both `None` ("kept flat") under [`BalanceTrend::MIN_POINTS`] points.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct BalanceTrend {
    #[serde(rename = "monthly")]
    pub monthly_slope: Option<i64>,
    pub band: Option<i64>,
    pub points: usize,
}

impl BalanceTrend {
    /// The fewest month-end balances a line is drawn through.
    pub const MIN_POINTS: usize = 4;

    #[must_use]
    pub const fn is_projected(&self) -> bool {
        self.monthly_slope.is_some()
    }
}

/// Fits the line through the month-end balances, keyed by month index (0 the oldest); missing
/// months are left out.
#[must_use]
#[allow(
    clippy::cast_precision_loss,
    reason = "the residuals are worked out in floats, as in PHP"
)]
pub fn fit(balances: &BTreeMap<i64, i64>) -> BalanceTrend {
    let points = balances.len();
    if points < BalanceTrend::MIN_POINTS {
        return BalanceTrend {
            points,
            ..BalanceTrend::default()
        };
    }

    let count = i64::try_from(points).expect("a few months");
    let sum_x: i64 = balances.keys().sum();
    let sum_y: i64 = balances.values().sum();
    let sum_xx: i64 = balances.keys().map(|x| x * x).sum();
    let sum_xy: i64 = balances.iter().map(|(x, y)| x * y).sum();
    let denominator = count * sum_xx - sum_x * sum_x;
    let numerator = count * sum_xy - sum_x * sum_y;

    BalanceTrend {
        monthly_slope: Some(rounded_division(numerator, denominator)),
        band: Some(residual_deviation(balances, numerator as f64 / denominator as f64)),
        points,
    }
}

/// The quotient rounded half away from zero; the divisor is positive.
const fn rounded_division(dividend: i64, divisor: i64) -> i64 {
    let sign = if dividend < 0 { -1 } else { 1 };

    sign * ((2 * dividend.abs() + divisor) / (2 * divisor))
}

#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    reason = "the residuals are worked out in floats, as in PHP"
)]
fn residual_deviation(balances: &BTreeMap<i64, i64>, slope: f64) -> i64 {
    let count = balances.len() as f64;
    let mean_x = balances.keys().sum::<i64>() as f64 / count;
    let mean_y = balances.values().sum::<i64>() as f64 / count;
    let squares: f64 = balances
        .iter()
        .map(|(x, y)| {
            let residual = *y as f64 - mean_y - slope * (*x as f64 - mean_x);
            residual * residual
        })
        .sum();

    round_half_away((squares / count).sqrt()) as i64
}
