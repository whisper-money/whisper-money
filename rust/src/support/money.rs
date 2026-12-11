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
    php_round_to(value, 0)
}

/// PHP's `round($value, $places)` (PHP 8.4 onwards): the edge is `(integral ± 0.5) / 10^places`
/// compared with the value itself, so `round(1.15, 1)` is `1.2` although `1.15 * 10` is
/// `11.499…`.
pub fn php_round_to(value: f64, places: i32) -> f64 {
    if !value.is_finite() || value == 0.0 {
        return value;
    }

    let exponent = 10_f64.powi(places.abs());
    let scale = |amount: f64| {
        if places > 0 {
            amount * exponent
        } else {
            amount / exponent
        }
    };
    let unscale = |amount: f64| {
        if places > 0 {
            amount / exponent
        } else {
            amount * exponent
        }
    };

    let scaled = scale(value);
    let mut integral = if value >= 0.0 { scaled.floor() } else { scaled.ceil() };
    let next = integral + 1.0_f64.copysign(value);
    if unscale(next) == value {
        integral = next;
    }
    if integral.abs() >= 1e16 {
        return value;
    }

    let edge_case = unscale(integral + 0.5_f64.copysign(integral)).abs();
    let rounded = if value.abs() >= edge_case {
        integral + 1.0_f64.copysign(integral)
    } else {
        integral
    };

    unscale(rounded)
}

/// A float as PHP's `json_encode()` writes it without `JSON_PRESERVE_ZERO_FRACTION`: a whole
/// value has no fraction, so `round(50.0, 1)` goes out as `50`.
#[must_use]
#[allow(
    clippy::cast_possible_truncation,
    reason = "checked to be whole and well within an i64"
)]
pub fn php_json_float(value: f64) -> serde_json::Value {
    if value.fract() == 0.0 && value.abs() < 9_007_199_254_740_992.0 {
        return serde_json::Value::from(value as i64);
    }

    serde_json::Value::from(value)
}

#[cfg(test)]
mod tests {
    use super::{php_round, php_round_to};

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

    /// What PHP 8.5's `round($value, 1)` answers for each value.
    #[test]
    fn it_rounds_to_places_as_php_does() {
        for (value, php) in [
            (1.15, 1.2),
            (-1.15, -1.2),
            (0.285, 0.3),
            (33.333_333, 33.3),
            (1.149_9, 1.1),
            (-0.04, -0.0),
        ] {
            assert_eq!(php_round_to(value, 1), php, "{value}");
        }
    }
}
