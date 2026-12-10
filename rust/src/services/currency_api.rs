//! `App\Services\CurrencyConversionService`: the day's rates of a base currency, read from the
//! free currency API (`@fawazahmed0/currency-api`, on jsDelivr with a Cloudflare Pages mirror).
//!
//! A release missing on a day (404) walks back up to a week, an unreachable source stops the walk,
//! and every failure degrades to no rates rather than an error. What a lookup found, empty or not,
//! is cached under `currency-rates:{currency}:{date}` for as long as it may hold, and memoized for
//! as long as one instance lives.

use std::collections::HashMap;

use laravel::cache;
use laravel::http::client::{self, Error};
use laravel::prelude::*;
use laravel::time::civil::Date;
use serde_json::{Map, Value};

/// A currency's rates: how many of each listed currency (lowercase code) one unit buys.
pub type Rates = Map<String, Value>;

const PRIMARY_URL: &str = "https://cdn.jsdelivr.net/npm/@fawazahmed0/currency-api@";
const FALLBACK_URL: &str = "https://currency-api.pages.dev/v1/";

const HISTORICAL_LOOKBACK_DAYS: i64 = 7;

/// The first day the sources publish a dated release: nothing earlier will ever exist, so dates
/// before it are answered without a request.
const FIRST_RELEASE_DATE: &str = "2024-03-02";

/// How old a date must be before a release missing from every source is a permanent gap rather
/// than one not published yet.
const MISSING_RELEASE_SETTLED_AFTER_DAYS: i64 = 7;

const HTTP_TIMEOUT_SECONDS: i64 = 5;

const CACHE_TTL_HISTORICAL_SECONDS: i64 = 60 * 60 * 24 * 30;
const CACHE_TTL_LATEST_SECONDS: i64 = 60 * 60 * 6;
const CACHE_TTL_UNAVAILABLE_SECONDS: i64 = 60 * 10;

/// What a walk over the sources found, and whether every source answered 404 for every date.
struct Fetched {
    rates: Rates,
    only_not_found: bool,
}

#[derive(Default)]
pub struct CurrencyApi {
    /// Keyed by `{currency}:{date}`.
    rates: HashMap<String, Rates>,
}

impl CurrencyApi {
    /// `quantity` of `source` in `target` on `date` (`Y-m-d` or `latest`), or 0 when the day has
    /// no rate for `source`: `convert()`.
    ///
    /// # Errors
    ///
    /// Fails when the cache can't be read, or the client refuses the request (a faked client with
    /// no answer for it).
    pub async fn convert(&mut self, source: &str, target: &str, quantity: f64, date: &str) -> laravel::Result<f64> {
        let (source, target) = (source.to_lowercase(), target.to_lowercase());
        if source == target {
            return Ok(quantity);
        }

        let rate = rate_of(self.rates_for(&target, date).await?, &source);
        let Some(rate) = rate.filter(|rate| *rate != 0.0) else {
            tracing::debug!(%source, %target, %date, "Currency rate not found");

            return Ok(0.0);
        };

        Ok(quantity / rate)
    }

    /// Every rate of `currency` on `date` (`Y-m-d` or `latest`), empty when no source has them:
    /// `getRatesForCurrency()`.
    ///
    /// # Errors
    ///
    /// Fails when the cache can't be read, or the client refuses the request.
    pub async fn rates_for(&mut self, currency: &str, date: &str) -> laravel::Result<&Rates> {
        let currency = currency.to_lowercase();
        let key = format!("{currency}:{date}");

        if !self.rates.contains_key(&key) {
            let rates = if predates_first_release(date) || !is_currency_code(&currency) {
                Rates::new()
            } else {
                cached_or_fetched(&currency, date, &format!("currency-rates:{key}")).await?
            };
            self.rates.insert(key.clone(), rates);
        }

        Ok(&self.rates[&key])
    }
}

/// A rate as a number, `None` when the map doesn't hold one for `currency`.
pub fn rate_of(rates: &Rates, currency: &str) -> Option<f64> {
    rates.get(currency).and_then(Value::as_f64)
}

async fn cached_or_fetched(currency: &str, date: &str, cache_key: &str) -> laravel::Result<Rates> {
    if let Some(rates) = cache::get::<Rates>(cache_key).await? {
        return Ok(rates);
    }

    let fetched = fetch(currency, date).await?;
    let ttl = cache_ttl_for(date, &fetched).seconds();
    // Losing a write (a deadlock between requests racing for the same key) costs a value the next
    // miss fetches again, which is no reason to fail the request that has the rates in hand.
    if let Err(error) = cache::put(cache_key, &fetched.rates, ttl).await {
        tracing::warn!(key = cache_key, %error, "Currency rate cache write failed");
    }

    Ok(fetched.rates)
}

/// Tries each source for each candidate date until one answers, `fetchRates()`.
async fn fetch(currency: &str, date: &str) -> laravel::Result<Fetched> {
    let mut only_not_found = true;

    for candidate in candidate_dates(date)? {
        let mut unreachable = false;
        for url in rate_urls(currency, &candidate) {
            let response = match client::get(&url).timeout(HTTP_TIMEOUT_SECONDS.seconds()).await {
                Ok(response) => response,
                Err(Error::Connection(error)) => {
                    unreachable = true;
                    only_not_found = false;
                    tracing::warn!(%currency, date = %candidate, %url, %error, "Currency rate source unreachable");
                    continue;
                }
                Err(error) => return Err(error.into()),
            };

            if response.status() == 404 {
                continue;
            }
            if response.successful() {
                let rates = response
                    .json::<Value>()
                    .ok()
                    .and_then(|mut body| body.get_mut(currency).map(Value::take))
                    .and_then(|rates| match rates {
                        Value::Object(rates) => Some(rates),
                        _ => None,
                    })
                    .unwrap_or_default();

                return Ok(Fetched {
                    rates,
                    only_not_found: false,
                });
            }

            only_not_found = false;
            tracing::warn!(%currency, date = %candidate, status = %response.status(), "Currency rate source returned an error");
        }

        // The same timeout would repeat for every earlier date.
        if unreachable {
            break;
        }
    }

    tracing::warn!(%currency, %date, "Currency rates unavailable");

    Ok(Fetched {
        rates: Rates::new(),
        only_not_found,
    })
}

/// Historical releases never change, `latest` does daily, and an empty answer is kept briefly
/// unless every source 404s for a date old enough for the gap to be permanent.
fn cache_ttl_for(date: &str, fetched: &Fetched) -> i64 {
    if fetched.rates.is_empty() {
        return if fetched.only_not_found && is_settled_historical_date(date) {
            CACHE_TTL_HISTORICAL_SECONDS
        } else {
            CACHE_TTL_UNAVAILABLE_SECONDS
        };
    }

    if date == "latest" {
        CACHE_TTL_LATEST_SECONDS
    } else {
        CACHE_TTL_HISTORICAL_SECONDS
    }
}

/// The date and the week before it, without the days before the first release.
fn candidate_dates(date: &str) -> laravel::Result<Vec<String>> {
    if date == "latest" {
        return Ok(vec![date.to_owned()]);
    }

    let day: Date = date.parse()?;

    Ok((0..=HISTORICAL_LOOKBACK_DAYS)
        .map(|days| (day - days.days()).to_string())
        .filter(|candidate| !predates_first_release(candidate))
        .collect())
}

/// Three letters, as every code the API publishes is. PHP requests anything three characters
/// long; anything else could only come back as 404s, after up to 16 requests, or reshape the URL.
fn is_currency_code(currency: &str) -> bool {
    currency.len() == 3 && currency.bytes().all(|byte| byte.is_ascii_lowercase())
}

fn predates_first_release(date: &str) -> bool {
    date != "latest" && date < FIRST_RELEASE_DATE
}

fn is_settled_historical_date(date: &str) -> bool {
    let settled = laravel::now().date() - MISSING_RELEASE_SETTLED_AFTER_DAYS.days();

    date != "latest" && date <= settled.to_string().as_str()
}

fn rate_urls(currency: &str, date: &str) -> [String; 2] {
    [
        format!("{PRIMARY_URL}{date}/v1/currencies/{currency}.min.json"),
        format!("{FALLBACK_URL}{date}/currencies/{currency}.min.json"),
    ]
}
