//! `App\Services\ExchangeRateService`: converting an amount between currencies with the day's
//! rates. They are read from `exchange_rates`, and a day the table doesn't hold is fetched from the
//! currency API ([`CurrencyApi`]) and stored there. Everything read is memoized for as long as one
//! instance lives (PHP's lives for the request; here one serves one request or computation).

use std::collections::{HashMap, HashSet};

use laravel::model::row;
use laravel::time::civil::Date;
use serde_json::Value;

use crate::currencies;
use crate::models::ExchangeRate;
use crate::services::currency_api::{CurrencyApi, Rates, rate_of};

type Key = (String, Date);

#[derive(Default)]
pub struct ExchangeRates {
    api: CurrencyApi,
    rates: HashMap<Key, Rates>,
    /// Days a preload found missing from the table, so they skip a second lookup there.
    database_misses: HashSet<Key>,
}

impl ExchangeRates {
    /// Reads the stored rates of every day in `dates` at once: `preloadRates()`. A day the table
    /// doesn't hold is fetched from the API when it is first converted on.
    ///
    /// # Errors
    ///
    /// Fails when the rates can't be read.
    pub async fn preload(&mut self, base_currency: &str, dates: &[Date]) -> laravel::Result<()> {
        let base = base_currency.to_lowercase();
        let mut missing: Vec<Date> = dates
            .iter()
            .map(|date| normalize(*date))
            .filter(|date| !self.rates.contains_key(&(base.clone(), *date)))
            .collect();
        missing.sort_unstable();
        missing.dedup();
        if missing.is_empty() {
            return Ok(());
        }

        let stored = ExchangeRate::query()
            .filter(ExchangeRate::base_currency.eq(&base) & ExchangeRate::date.is_in(missing.clone()))
            .get()
            .await?;
        for date in missing {
            let key = (base.clone(), date);
            match stored.iter().find(|row| row.date == date) {
                Some(row) => {
                    self.rates.insert(key, object(&row.rates));
                }
                None => {
                    self.database_misses.insert(key);
                }
            }
        }

        Ok(())
    }

    /// Every rate of `base_currency` on `date`, a future day reading today's: `getRates()`. A day
    /// the table doesn't hold is fetched from the API, and stored when it has any rate.
    ///
    /// # Errors
    ///
    /// Fails when the rates can't be read or stored.
    pub async fn rates(&mut self, base_currency: &str, date: Date) -> laravel::Result<&Rates> {
        let key = (base_currency.to_lowercase(), normalize(date));
        if !self.rates.contains_key(&key) {
            let rates = self.read(&key).await?;
            self.rates.insert(key.clone(), rates);
        }

        Ok(&self.rates[&key])
    }

    async fn read(&mut self, key: &Key) -> laravel::Result<Rates> {
        let (base, date) = key;
        if !self.database_misses.contains(key) {
            let stored = ExchangeRate::query()
                .filter(ExchangeRate::base_currency.eq(base) & ExchangeRate::date.eq(*date))
                .first()
                .await?;
            if let Some(stored) = stored {
                return Ok(object(&stored.rates));
            }
        }

        let rates = self.api.rates_for(base, &date.to_string()).await?.clone();
        if !rates.is_empty() {
            ExchangeRate::upsert(
                row!([ExchangeRate {
                    base_currency: base,
                    date: *date,
                    rates: Value::Object(rates.clone()),
                }]),
                (ExchangeRate::base_currency, ExchangeRate::date),
                [ExchangeRate::rates],
            )
            .await?;
        }

        Ok(rates)
    }

    /// `amount` in `source`'s minor units, as `target`'s minor units on `date`: `convert()`. The
    /// rate applies to major units, as the two currencies may keep a different number of
    /// decimals. Without a rate the amount comes back unconverted, but rescaled to the target.
    ///
    /// # Errors
    ///
    /// Fails when the rates can't be read.
    pub async fn convert(&mut self, source: &str, target: &str, amount: i64, date: Date) -> laravel::Result<i64> {
        let (source, target) = (source.to_lowercase(), target.to_lowercase());
        if source == target || amount == 0 {
            return Ok(amount);
        }

        let rate = rate_of(self.rates(&target, date).await?, &source).filter(|rate| *rate != 0.0);
        let major = to_major(amount, &source);
        let Some(rate) = rate else {
            tracing::warn!(%source, %target, %date, "Exchange rate not found, returning unconverted amount");

            return Ok(to_minor(major, &target));
        };

        Ok(to_minor(major / rate, &target))
    }

    /// The same conversion as [`convert`](Self::convert), but `None` when the day holds no rate
    /// for the pair: `convertOrNull()`, for a figure shown or stored as a conversion.
    ///
    /// # Errors
    ///
    /// Fails when the rates can't be read.
    pub async fn convert_or_null(
        &mut self,
        source: &str,
        target: &str,
        amount: i64,
        date: Date,
    ) -> laravel::Result<Option<i64>> {
        if source.eq_ignore_ascii_case(target) {
            return Ok(Some(amount));
        }

        let rates = self.rates(target, date).await?;
        if !rates.get(&source.to_lowercase()).is_some_and(is_filled) {
            return Ok(None);
        }

        self.convert(source, target, amount, date).await.map(Some)
    }
}

/// PHP's `! empty()` on a decoded JSON value.
fn is_filled(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(value) => *value,
        Value::Number(number) => number.as_f64() != Some(0.0),
        Value::String(text) => !text.is_empty() && text != "0",
        Value::Array(items) => !items.is_empty(),
        Value::Object(map) => !map.is_empty(),
    }
}

fn object(rates: &Value) -> Rates {
    rates.as_object().cloned().unwrap_or_default()
}

/// A day in the future reads today's rates.
fn normalize(date: Date) -> Date {
    date.min(laravel::now().date())
}

#[allow(clippy::cast_precision_loss, reason = "minor units fit an f64")]
fn to_major(amount: i64, currency: &str) -> f64 {
    amount as f64 / 10_f64.powi(i32::from(currencies::decimals_of(currency)))
}

#[allow(clippy::cast_possible_truncation, reason = "minor units fit an i64")]
fn to_minor(major: f64, currency: &str) -> i64 {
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
