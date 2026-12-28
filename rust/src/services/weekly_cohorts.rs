//! The weeks the stats reports group signups by, Monday to Sunday, and which of them stand out.

use laravel::time::ToSpan;
use laravel::time::civil::Date;

/// A week with more than this many times the median volume is a surge.
const SURGE_MULTIPLIER: f64 = 2.5;

/// The Monday of the day's week.
#[must_use]
pub fn start_of_week(day: Date) -> Date {
    day.saturating_sub(i64::from(day.weekday().to_monday_zero_offset()).days())
}

/// MySQL's `YEARWEEK(…, 3)`: the ISO year and week, as `202625`.
#[must_use]
pub fn year_week(day: Date) -> i64 {
    let iso = day.iso_week_date();
    i64::from(iso.year()) * 100 + i64::from(iso.week())
}

/// The ISO year and week, as `2026-W25`.
#[must_use]
pub fn week_label(day: Date) -> String {
    let iso = day.iso_week_date();
    format!("{}-W{:02}", iso.year(), iso.week())
}

/// Which weeks' volume is an outlier (a launch, a video), so that a different acquisition wave
/// isn't read as an organic trend. The median leaves the empty weeks out.
#[must_use]
#[allow(clippy::cast_precision_loss, reason = "head counts")]
pub fn surges(volumes: &[i64]) -> Vec<bool> {
    let mut non_zero: Vec<i64> = volumes.iter().copied().filter(|volume| *volume > 0).collect();
    non_zero.sort_unstable();
    let median = match non_zero.len() {
        0 => return vec![false; volumes.len()],
        count if count % 2 == 1 => non_zero[count / 2] as f64,
        count => (non_zero[count / 2 - 1] + non_zero[count / 2]) as f64 / 2.0,
    };

    volumes
        .iter()
        .map(|volume| *volume as f64 > SURGE_MULTIPLIER * median)
        .collect()
}
