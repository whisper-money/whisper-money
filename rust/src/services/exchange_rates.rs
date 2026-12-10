//! `App\Services\ExchangeRateService`: converting an amount between currencies with the day's
//! rates, memoized for as long as one instance lives (PHP's lives for the request; here one
//! serves one metrics computation).
//!
//! Partial (TODO(B11)): only the rates already stored in `exchange_rates` are read. A day without
//! them isn't fetched from the currency API (`CurrencyConversionService`), so its amounts stay
//! unconverted (rescaled to the target), as PHP does when the API has nothing either.

use std::collections::HashMap;

use laravel::time::civil::Date;
use serde_json::Value;

use crate::currencies;
use crate::models::ExchangeRate;

/// The rates of each base currency and day read so far, `None` for a day the table doesn't have.
#[derive(Default)]
pub struct ExchangeRates {
    rates: HashMap<(String, Date), Option<Value>>,
}

impl ExchangeRates {
    /// Reads the rates of every day in `dates` at once: `preloadRates`.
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
            let rates = stored.iter().find(|row| row.date == date).map(|row| row.rates.clone());
            self.rates.insert((base.clone(), date), rates);
        }

        Ok(())
    }

    /// `amount` in `source`'s minor units, as `target`'s minor units on `date`. The rate applies to
    /// major units, as the two currencies may keep a different number of decimals.
    ///
    /// # Errors
    ///
    /// Fails when the rates can't be read.
    pub async fn convert(&mut self, source: &str, target: &str, amount: i64, date: Date) -> laravel::Result<i64> {
        let (source, target) = (source.to_lowercase(), target.to_lowercase());
        if source == target || amount == 0 {
            return Ok(amount);
        }

        self.preload(&target, &[date]).await?;
        let rate = self.rates[&(target.clone(), normalize(date))]
            .as_ref()
            .and_then(|rates| rates.get(&source))
            .and_then(Value::as_f64)
            .filter(|rate| *rate != 0.0);

        let major = to_major(amount, &source);
        let Some(rate) = rate else {
            tracing::warn!(%source, %target, %date, "Exchange rate not found, returning unconverted amount");

            return Ok(to_minor(major, &target));
        };

        Ok(to_minor(major / rate, &target))
    }
}

/// A day in the future reads today's rates.
fn normalize(date: Date) -> Date {
    date.min(laravel::now().date())
}

#[allow(clippy::cast_precision_loss, reason = "minor units fit an f64")]
fn to_major(amount: i64, currency: &str) -> f64 {
    amount as f64 / 10_f64.powi(i32::from(currencies::decimals_of(currency)))
}

/// Rounded half away from zero, as PHP's `round` does.
#[allow(clippy::cast_possible_truncation, reason = "minor units fit an i64")]
fn to_minor(major: f64, currency: &str) -> i64 {
    (major * 10_f64.powi(i32::from(currencies::decimals_of(currency)))).round() as i64
}
