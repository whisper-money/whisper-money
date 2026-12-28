//! `App\Support\Money`'s conversions between a currency's stored minor units and major units.

use crate::currencies;

/// A stored amount in major units: `Money::toMajor()`.
#[allow(clippy::cast_precision_loss, reason = "minor units fit an f64")]
pub fn to_major(amount: i64, currency: &str) -> f64 {
    amount as f64 / 10_f64.powi(i32::from(currencies::decimals_of(currency)))
}

/// A stored amount with its currency's symbol (or code) and its own decimals, locale-blind:
/// `Money::format()`, as the budget emails write it (`€1,234.50`, `COP 1,500`, `R$-23.99`).
pub fn format(amount: i64, currency: &str) -> String {
    let symbol = match currency.to_ascii_lowercase().as_str() {
        "eur" => "€".to_owned(),
        "gbp" => "£".to_owned(),
        "usd" => "$".to_owned(),
        "jpy" => "¥".to_owned(),
        "brl" => "R$".to_owned(),
        _ => format!("{} ", currency.to_ascii_uppercase()),
    };

    symbol + &number_format(to_major(amount, currency), currencies::decimals_of(currency))
}

/// PHP's `number_format($value, $decimals)`: rounded as `round()` rounds, thousands grouped with
/// commas, never `-0`.
pub fn number_format(value: f64, decimals: u8) -> String {
    let rounded = round_half_away_to(value, i32::from(decimals));
    let digits = format!("{:.*}", usize::from(decimals), rounded.abs());
    let (integral, fraction) = digits
        .split_once('.')
        .map_or((digits.as_str(), None), |(i, f)| (i, Some(f)));

    let mut grouped = String::with_capacity(digits.len() + integral.len() / 3);
    for (index, digit) in integral.chars().enumerate() {
        if index > 0 && (integral.len() - index) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    if let Some(fraction) = fraction {
        grouped.push('.');
        grouped.push_str(fraction);
    }
    let is_zero = digits.chars().all(|digit| matches!(digit, '0' | '.'));

    if rounded < 0.0 && !is_zero {
        format!("-{grouped}")
    } else {
        grouped
    }
}

/// Major units as a stored amount, rounded as PHP rounds: `Money::toMinor()`.
#[allow(clippy::cast_possible_truncation, reason = "minor units fit an i64")]
pub fn to_minor(major: f64, currency: &str) -> i64 {
    round_half_away(major * 10_f64.powi(i32::from(currencies::decimals_of(currency)))) as i64
}

/// PHP's `round($value)` (`_php_math_round` with no places, PHP 8.4 onwards): half away from
/// zero, except that it compares the value with `integral ± 0.5` as a float, so between 2^52 and
/// 1e16, where that sum rounds to an even integer, an even integer moves one away from zero.
pub fn round_half_away(value: f64) -> f64 {
    round_half_away_to(value, 0)
}

/// PHP's `round($value, $places)` (PHP 8.4 onwards): the edge is `(integral ± 0.5) / 10^places`
/// compared with the value itself, so `round(1.15, 1)` is `1.2` although `1.15 * 10` is
/// `11.499…`.
pub fn round_half_away_to(value: f64, places: i32) -> f64 {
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
pub fn json_float(value: f64) -> serde_json::Value {
    if value.fract() == 0.0 && value.abs() < 9_007_199_254_740_992.0 {
        return serde_json::Value::from(value as i64);
    }

    serde_json::Value::from(value)
}

/// A float as PHP writes it into a string (`echo`, Blade's `{{ }}`): 14 significant digits with
/// the trailing zeros dropped, so `125.0` reads `125` and `25 / 5.2` reads `4.8076923076923`.
#[must_use]
pub fn float_text(value: f64) -> String {
    if value == 0.0 {
        return "0".to_owned();
    }
    let scientific = format!("{value:.13e}");
    let exponent: i32 = scientific
        .split_once('e')
        .and_then(|(_, exponent)| exponent.parse().ok())
        .unwrap_or(0);
    let decimals = usize::try_from(13 - exponent).unwrap_or(0);
    let fixed = format!("{value:.decimals$}");

    if fixed.contains('.') {
        fixed.trim_end_matches('0').trim_end_matches('.').to_owned()
    } else {
        fixed
    }
}

#[cfg(test)]
mod tests {
    use super::{round_half_away, round_half_away_to, to_minor};

    #[test]
    fn major_units_become_the_integer_the_database_stores() {
        for (major, currency, minor) in [
            (3.99, "eur", 399),
            (123_456.0, "cop", 123_456),
            (1234.56, "cop", 1235),
            (35.135, "kwd", 35_135),
            (0.001_234_56, "btc", 123_456),
            (-3.99, "eur", -399),
            (3.995, "eur", 400),
        ] {
            assert_eq!(to_minor(major, currency), minor, "{major} {currency}");
        }
    }

    /// What PHP 8.5's `round()` answers for each value.
    #[test]
    fn it_rounds_half_away_from_zero() {
        for (value, rounded) in [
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
            assert_eq!(round_half_away(value), rounded, "{value}");
        }
    }

    /// What PHP 8.5's `round($value, 1)` answers for each value.
    #[test]
    fn it_rounds_to_places_half_away_from_zero() {
        for (value, rounded) in [
            (1.15, 1.2),
            (-1.15, -1.2),
            (0.285, 0.3),
            (33.333_333, 33.3),
            (1.149_9, 1.1),
            (-0.04, -0.0),
        ] {
            assert_eq!(round_half_away_to(value, 1), rounded, "{value}");
        }
    }
}
