//! `App\Support\Money`'s conversions between a currency's stored minor units and major units.

use crate::currencies;

/// A stored amount in major units: `Money::toMajor()`.
#[allow(clippy::cast_precision_loss, reason = "minor units fit an f64")]
pub fn to_major(amount: i64, currency: &str) -> f64 {
    amount as f64 / 10_f64.powi(i32::from(currencies::decimals_of(currency)))
}

/// Major units as a stored amount, rounded as PHP rounds: `Money::toMinor()`.
#[allow(clippy::cast_possible_truncation, reason = "minor units fit an i64")]
pub fn to_minor(major: f64, currency: &str) -> i64 {
    php_round(major * 10_f64.powi(i32::from(currencies::decimals_of(currency)))) as i64
}

/// PHP's `round($value)` (`_php_math_round` with no places, PHP 8.4 onwards): half away from
/// zero, except that it compares the value with `integral ± 0.5` as a float, so between 2^52 and
/// 1e16, where that sum rounds to an even integer, an even integer moves one away from zero.
pub fn php_round(value: f64) -> f64 {
    if !value.is_finite() || value == 0.0 {
        return value;
    }

    let mut integral = if value >= 0.0 { value.floor() } else { value.ceil() };
    let next = integral + 1.0_f64.copysign(value);
    if next == value {
        integral = next;
    }
    if integral.abs() >= 1e16 {
        return value;
    }

    let edge_case = (integral + 0.5_f64.copysign(integral)).abs();
    if value.abs() >= edge_case {
        integral + 1.0_f64.copysign(integral)
    } else {
        integral
    }
}

#[cfg(test)]
mod tests {
    use super::php_round;

    /// What PHP 8.5's `round()` answers for each value.
    #[test]
    fn it_rounds_as_php_does() {
        for (value, php) in [
            (2.5, 3.0),
            (-2.5, -3.0),
            (2.499_999_999_999_999_6, 2.0),
            (0.499_999_999_999_999_94, 0.0),
            (-0.7, -1.0),
            (-0.3, 0.0),
            (28.499_999_999_999_996, 28.0),
            (4_503_599_627_370_495.5, 4_503_599_627_370_496.0),
            (5_196_733_481_811_432.0, 5_196_733_481_811_433.0),
            (5_196_733_481_811_433.0, 5_196_733_481_811_433.0),
            (-5_196_733_481_811_432.0, -5_196_733_481_811_433.0),
            (12_000_000_000_000_000.0, 12_000_000_000_000_000.0),
        ] {
            assert_eq!(php_round(value), php, "{value}");
        }
    }
}
