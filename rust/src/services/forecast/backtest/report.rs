//! `BacktestReport`: sums observations up into aggregate figures per series and horizon, the only
//! thing the backtest ever shows.

use std::collections::BTreeMap;

use super::Observation;

/// One reported row: the figures of a series at a horizon.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub series: &'static str,
    pub horizon: i32,
    pub count: usize,
    /// The median of |actual - forecast| / |actual|, over the observations whose actual is large
    /// enough to divide by.
    pub median_error: Option<f64>,
    /// Percentiles of actual / forecast, over the observations whose forecast is a clear
    /// positive figure.
    pub p10: Option<f64>,
    pub p90: Option<f64>,
    /// The share of actuals within the forecast's band, for the series that have one.
    pub inside_band: Option<f64>,
    /// sum |actual - forecast| / sum |actual| (WAPE).
    pub weighted_error: Option<f64>,
    /// The share of actuals above the forecast, which tells a bias.
    pub above: f64,
    /// The 80th percentile of |actual - forecast| / |forecast|, the band (as a share of the
    /// forecast) that would hold 80 % of actuals.
    pub band_for_80: Option<f64>,
}

#[derive(Default)]
pub struct Report {
    observations: BTreeMap<&'static str, BTreeMap<i32, Vec<Observation>>>,
}

impl Report {
    pub fn add(&mut self, observations: Vec<Observation>) {
        for observation in observations {
            self.observations
                .entry(observation.series)
                .or_default()
                .entry(observation.horizon)
                .or_default()
                .push(observation);
        }
    }

    /// The rows of `series` in that order, by horizon; those with fewer than `min_count`
    /// observations are left out.
    #[must_use]
    pub fn rows(&self, series: &[&'static str], min_count: usize) -> Vec<Row> {
        let mut rows = Vec::new();
        for name in series {
            let Some(by_horizon) = self.observations.get(name) else {
                continue;
            };
            for (horizon, observations) in by_horizon {
                if observations.len() >= min_count {
                    rows.push(summary(name, *horizon, observations));
                }
            }
        }

        rows
    }
}

#[allow(clippy::cast_precision_loss, reason = "counts and minor units are far below 2^53")]
fn summary(series: &'static str, horizon: i32, observations: &[Observation]) -> Row {
    let errors = present(observations.iter().map(Observation::absolute_percent_error));
    let ratios = present(observations.iter().map(Observation::actual_over_forecast));
    let banded: Vec<&Observation> = observations
        .iter()
        .filter(|observation| observation.band.is_some())
        .collect();
    let actual: i64 = observations.iter().map(|observation| observation.actual.abs()).sum();
    let missed: i64 = observations
        .iter()
        .map(|observation| (observation.actual - observation.forecast).abs())
        .sum();
    let above = observations
        .iter()
        .filter(|observation| observation.actual > observation.forecast)
        .count();

    Row {
        series,
        horizon,
        count: observations.len(),
        median_error: percentile(errors, 0.5),
        p10: percentile(ratios.clone(), 0.1),
        p90: percentile(ratios, 0.9),
        inside_band: (!banded.is_empty()).then(|| {
            banded.iter().filter(|observation| observation.is_inside_band()).count() as f64 / banded.len() as f64
        }),
        weighted_error: (actual != 0).then(|| missed as f64 / actual as f64),
        above: above as f64 / observations.len() as f64,
        band_for_80: percentile(present(observations.iter().map(Observation::error_over_forecast)), 0.8),
    }
}

fn present(values: impl Iterator<Item = Option<f64>>) -> Vec<f64> {
    values.flatten().collect()
}

/// The percentile by linear interpolation between the closest ranks.
#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "ranks are small non-negative numbers"
)]
fn percentile(mut values: Vec<f64>, percentile: f64) -> Option<f64> {
    if values.is_empty() {
        return None;
    }

    values.sort_by(f64::total_cmp);
    let rank = percentile * (values.len() - 1) as f64;
    let (lower, upper) = (rank.floor() as usize, rank.ceil() as usize);

    Some(values[lower] + (values[upper] - values[lower]) * (rank - lower as f64))
}
