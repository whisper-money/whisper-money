//! A Binance spot account as one portfolio in its account's currency, valued from Binance's own
//! prices today and from its daily snapshots for the days before.
//!
//! Signed requests carry `timestamp` (the wall clock, in milliseconds) and an HMAC-SHA256 of their
//! query string, both computed again on every attempt. A 429 is retried after 10, 30 and 60
//! seconds, the public ticker included.

use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

use hmac::{Hmac, KeyInit, Mac};
use laravel::http::client::{PendingRequest, Response};
use laravel::time::civil::{Date, DateTime};
use laravel::time::tz::TimeZone;
use laravel::time::{Timestamp, ToSpan};
use serde_json::{Value, json};
use sha2::Sha256;

use super::bitpanda::{write_balance, write_balance_on};
use super::indexa_capital::last_synced_date;
use super::kraken::{is_rate_limited, last_invested_amount, urlencode};
use super::wise::value_type;
use super::{BankingError, Synced, transport};
use crate::enums::BankingProvider;
use crate::jobs::banking::SyncBinanceHistoricalBalancesJob;
use crate::models::{Account, BankingConnection, User};
use crate::services::currency_api::CurrencyApi;
use crate::support::{loose_casts, money, sleep};

const BASE_URL: &str = "https://api.binance.com";
const PROVIDER: BankingProvider = BankingProvider::Binance;

/// Seconds before each retry of a rate-limited request.
const RETRY_BACKOFF_SECONDS: [i64; 3] = [10, 30, 60];

/// The Binance quote asset each fiat currency is priced in.
const FIAT_QUOTE_MAP: [(&str, &str); 7] = [
    ("USD", "USDT"),
    ("EUR", "EUR"),
    ("GBP", "GBP"),
    ("JPY", "JPY"),
    ("AUD", "AUD"),
    ("BRL", "BRL"),
    ("TRY", "TRY"),
];

/// Stablecoins pegged 1:1 to the dollar.
const USD_STABLECOINS: [&str; 5] = ["USDT", "USDC", "BUSD", "FDUSD", "TUSD"];

const SNAPSHOT_MAX_DAYS: i64 = 180;
const SNAPSHOT_WINDOW_DAYS: i64 = 30;
/// The widest window Binance answers deposit and withdrawal history for.
const HISTORY_WINDOW_DAYS: i64 = 90;
/// About two years of history windows.
const HISTORY_WINDOWS: i64 = 8;
const HISTORY_PAGE_SIZE: usize = 1000;
/// Seconds between calls, to stay under Binance's rate limits.
const THROTTLE_SECONDS: i64 = 1;

#[derive(Debug, Clone)]
pub struct BinanceClient {
    api_key: String,
    api_secret: String,
}

/// The two histories the invested amount is netted from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum History {
    Deposits,
    Withdrawals,
}

impl BinanceClient {
    #[must_use]
    pub fn new(api_key: impl Into<String>, api_secret: impl Into<String>) -> Self {
        Self {
            api_key: api_key.into(),
            api_secret: api_secret.into(),
        }
    }

    /// The account and its balances, zero-balance assets left out.
    ///
    /// # Errors
    ///
    /// The provider failing, or an answer that isn't an array.
    pub async fn account(&self) -> Result<Value, BankingError> {
        self.signed("/api/v3/account", &[("omitZeroBalances", "true".to_owned())])
            .await
    }

    /// The price of every trading pair.
    ///
    /// # Errors
    ///
    /// The provider failing, or an answer that isn't an array.
    pub async fn ticker_prices(&self) -> Result<Value, BankingError> {
        let answer = retrying(|| self.client().get("/api/v3/ticker/price"), None).await?;

        returned("getTickerPrices", answer)
    }

    /// Daily spot snapshots between two times, in milliseconds.
    ///
    /// # Errors
    ///
    /// The provider failing, or an answer that isn't an array.
    pub async fn account_snapshots(&self, start: i64, end: i64, limit: i64) -> Result<Value, BankingError> {
        let params = [
            ("type", "SPOT".to_owned()),
            ("startTime", start.to_string()),
            ("endTime", end.to_string()),
            ("limit", limit.to_string()),
        ];

        self.signed("/sapi/v1/accountSnapshot", &params).await
    }

    async fn history(&self, history: History, start: i64, end: i64, offset: usize) -> Result<Value, BankingError> {
        let path = match history {
            History::Deposits => "/sapi/v1/capital/deposit/hisrec",
            History::Withdrawals => "/sapi/v1/capital/withdraw/history",
        };
        let params = [
            ("offset", offset.to_string()),
            ("limit", HISTORY_PAGE_SIZE.to_string()),
            ("startTime", start.to_string()),
            ("endTime", end.to_string()),
        ];

        self.signed(path, &params).await
    }

    /// A signed request, with a fresh timestamp and signature on every attempt.
    async fn signed(&self, path: &str, params: &[(&str, String)]) -> Result<Value, BankingError> {
        let answer = retrying(
            || {
                let mut query: Vec<String> = params
                    .iter()
                    .map(|(key, value)| format!("{key}={}", urlencode(value)))
                    .collect();
                query.push(format!("timestamp={}", wall_clock_millis()));
                let query = query.join("&");
                let signature = sign(&query, &self.api_secret);
                self.client()
                    .header("X-MBX-APIKEY", &self.api_key)
                    .get(format!("{path}?{query}&signature={signature}"))
            },
            Some(log_failure),
        )
        .await?;

        returned("signedRequest", answer)
    }

    fn client(&self) -> PendingRequest {
        transport::client(BASE_URL).accept_json()
    }
}

/// A request with the 429 backoff, its answer decoded: null when it isn't JSON.
async fn retrying(send: impl Fn() -> PendingRequest, log: Option<fn(&Response)>) -> Result<Value, BankingError> {
    retrying_for(PROVIDER, || Ok(send()), log).await
}

/// A request built afresh on each attempt, retried after 10, 30 and 60 seconds while the answer is
/// a 429. The answer is decoded: null when it isn't JSON.
pub(super) async fn retrying_for(
    provider: BankingProvider,
    send: impl Fn() -> Result<PendingRequest, BankingError>,
    log: Option<fn(&Response)>,
) -> Result<Value, BankingError> {
    let mut pauses = RETRY_BACKOFF_SECONDS.iter();
    loop {
        match transport::send(provider, send()?, log).await {
            Ok(response) => return Ok(response.json::<Value>().unwrap_or(Value::Null)),
            Err(error) if is_rate_limited(&error) => match pauses.next() {
                Some(seconds) => sleep::seconds(*seconds).await,
                None => return Err(error),
            },
            Err(error) => return Err(error),
        }
    }
}

/// Refuses an answer that isn't a list or an object. The message is worded as the PHP client's type
/// error, so `method` is the name the method had there.
fn returned(method: &str, answer: Value) -> Result<Value, BankingError> {
    match answer {
        Value::Array(_) | Value::Object(_) => Ok(answer),
        other => Err(BankingError::Malformed(format!(
            "App\\Services\\Banking\\BinanceClient::{method}(): Return value must be of type array, {} returned",
            value_type(&other)
        ))),
    }
}

/// The wall clock, in milliseconds since the epoch.
#[expect(clippy::disallowed_methods, reason = "the exchange checks the wall clock")]
fn wall_clock_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX))
}

/// The HMAC-SHA256 of the query string, in hex.
#[must_use]
pub fn sign(query: &str, secret: &str) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("HMAC takes a key of any length");
    mac.update(query.as_bytes());

    hex::encode(mac.finalize().into_bytes())
}

fn log_failure(response: &Response) {
    transport::log_failure("Binance", response);
}

/// Syncs every account of the connection: a first sync records today's value of each account and
/// leaves its history to [`SyncBinanceHistoricalBalancesJob`], half a minute later; any other runs
/// the full sync. Its sync log carries no metadata.
///
/// # Errors
///
/// An account's sync failing.
pub async fn sync(connection: &BankingConnection, is_first_sync: bool) -> laravel::Result<Synced> {
    let client = client_of(connection);
    let mut rates = CurrencyApi::default();
    let accounts = connection.accounts().order_by(Account::id).get().await?;
    let mut balances_given = Vec::new();
    for account in accounts {
        let account_id = account.id;
        let was_given = if is_first_sync {
            let was_given = sync_current_balance(&account, &client, &mut rates, None).await?;
            SyncBinanceHistoricalBalancesJob::queue(account).await?;
            was_given
        } else {
            sync_account(&account, &client, &mut rates, false).await?
        };
        if was_given {
            balances_given.push(account_id);
        }
    }

    Ok(Synced::balances(balances_given))
}

/// The client of a connection's stored key and secret.
#[must_use]
pub fn client_of(connection: &BankingConnection) -> BinanceClient {
    let api_key = connection.api_token.as_ref().map(|key| key.as_str().to_owned());
    let api_secret = connection.api_secret.as_ref().map(|secret| secret.as_str().to_owned());

    BinanceClient::new(api_key.unwrap_or_default(), api_secret.unwrap_or_default())
}

/// Syncs one account: the days since the last recorded balance (half a year on a first sync), then
/// today's value with the invested amount, worked out from the deposit and withdrawal history on a
/// first sync and carried over otherwise. An account without an external id is left alone. Returns
/// whether today's value was recorded.
///
/// # Errors
///
/// The provider failing, or a payload of an unexpected shape.
pub async fn sync_account(
    account: &Account,
    client: &BinanceClient,
    rates: &mut CurrencyApi,
    is_first_sync: bool,
) -> laravel::Result<bool> {
    if !loose_casts::bool(&json!(account.external_account_id)) {
        return Ok(false);
    }
    if sync_historical_balances(account, client, rates, is_first_sync).await? {
        sleep::seconds(THROTTLE_SECONDS).await;
    }
    let invested = if is_first_sync {
        let invested = invested_amount(account, client, rates).await?;
        sleep::seconds(THROTTLE_SECONDS).await;
        invested
    } else {
        last_invested_amount(account).await?
    };

    sync_current_balance(account, client, rates, invested).await
}

/// Today's value of the account at Binance's prices, with the invested amount when there is one.
/// An account holding nothing is left alone. Returns whether the value was recorded.
///
/// # Errors
///
/// The provider failing, or a payload of an unexpected shape.
pub async fn sync_current_balance(
    account: &Account,
    client: &BinanceClient,
    rates: &mut CurrencyApi,
    invested: Option<i64>,
) -> laravel::Result<bool> {
    let account_data = client.account().await?;
    let balances = key(&account_data, "balances")?;
    if !loose_casts::bool(balances) {
        return Ok(false);
    }
    let prices = price_map(&client.ticker_prices().await?)?;
    let currency = account.currency_code.to_uppercase();
    if !matches!(balances, Value::Array(_) | Value::Object(_)) {
        return Err(BankingError::Malformed(format!(
            "App\\Services\\Banking\\BinanceBalanceSyncService::calculateTotalValue(): Argument #1 ($balances) must be of type array, {} given",
            value_type(balances)
        ))
        .into());
    }

    let mut total = 0.0;
    for balance in each(balances)? {
        let asset = loose_casts::string(key(&balance, "asset")?).unwrap_or_default();
        let quantity = loose_casts::float(key(&balance, "free")?) + loose_casts::float(key(&balance, "locked")?);
        if quantity <= 0.0 {
            continue;
        }
        total += in_fiat(&asset, quantity, &prices, &currency, rates).await?;
    }

    write_balance(account, money::to_minor(total, &currency), invested).await?;

    Ok(true)
}

/// Rebuilds the account's past daily balances from Binance's daily snapshots, each valued at what
/// Binance put the whole account at in BTC, converted on that day. A day whose BTC the rate
/// provider can't price is left alone rather than written as an empty portfolio. Returns whether
/// Binance was asked.
///
/// # Errors
///
/// The provider failing, or a payload of an unexpected shape.
pub async fn sync_historical_balances(
    account: &Account,
    client: &BinanceClient,
    rates: &mut CurrencyApi,
    is_first_sync: bool,
) -> laravel::Result<bool> {
    let currency = account.currency_code.to_uppercase();
    let now = laravel::now().timestamp();
    let end = now - 24.hours();
    let start = match last_synced_date(account, is_first_sync).await? {
        Some(date) => start_of_day(date.parse::<Date>()?.tomorrow()?)?,
        None => now - (SNAPSHOT_MAX_DAYS * 24).hours(),
    };
    if start >= end {
        return Ok(false);
    }

    let snapshots = all_snapshots(client, start, end).await?;
    let (mut synced, mut unpriced, mut without_valuation) = (0, 0, 0);
    for snapshot in &snapshots {
        let Some(update_time) = present(snapshot, "updateTime") else {
            continue;
        };
        let Some(btc) = snapshot.get("data").and_then(|data| present(data, "totalAssetOfBtc")) else {
            without_valuation += 1;
            continue;
        };
        let date = date_of_millis(update_time)?;
        let btc = loose_casts::float(btc);
        let total = rates.convert("BTC", &currency, btc, &date.to_string()).await?;
        if btc > 0.0 && total <= 0.0 {
            unpriced += 1;
            continue;
        }
        write_balance_on(account, date, money::to_minor(total, &currency), None).await?;
        synced += 1;
    }
    if !snapshots.is_empty() {
        tracing::info!(
            account_id = %account.id,
            days_synced = synced,
            currency,
            unpriced_days = unpriced,
            days_without_valuation = without_valuation,
            "Synced Binance historical balances"
        );
    }

    Ok(true)
}

/// The snapshots of every 30-day window from `start` to `end`.
async fn all_snapshots(client: &BinanceClient, start: Timestamp, end: Timestamp) -> laravel::Result<Vec<Value>> {
    let mut snapshots = Vec::new();
    let mut window_start = start;
    while window_start < end {
        if window_start != start {
            sleep::seconds(THROTTLE_SECONDS).await;
        }
        let window_end = (window_start + (SNAPSHOT_WINDOW_DAYS * 24).hours()).min(end);
        let next_day = start_of_day(date_of(window_end).tomorrow()?)?;
        // The window ends at the next midnight, so its last day is asked for whole.
        let response = client
            .account_snapshots(millis(window_start), millis(next_day), SNAPSHOT_WINDOW_DAYS)
            .await?;
        snapshots.extend(each(key(&response, "snapshotVos")?)?);
        window_start = next_day;
    }

    Ok(snapshots)
}

/// The net invested amount in the user's currency: completed deposits less completed withdrawals,
/// internal transfers left out. `None` without any history.
async fn invested_amount(
    account: &Account,
    client: &BinanceClient,
    rates: &mut CurrencyApi,
) -> laravel::Result<Option<i64>> {
    let user = User::query()
        .filter(User::id.eq(account.user_id))
        .first()
        .await?
        .ok_or_else(|| laravel::Error::msg("Attempt to read property \"currency_code\" on null"))?;
    let currency = user.currency_code.to_uppercase();

    let deposits = history(client, History::Deposits).await?;
    sleep::seconds(THROTTLE_SECONDS).await;
    let withdrawals = history(client, History::Withdrawals).await?;
    if deposits.is_empty() && withdrawals.is_empty() {
        return Ok(None);
    }

    let deposited = completed_total(&deposits, History::Deposits, &currency, rates).await?;
    let withdrawn = completed_total(&withdrawals, History::Withdrawals, &currency, rates).await?;

    Ok(Some(money::to_minor(deposited - withdrawn, &currency)))
}

/// Every record of a history, in 90-day windows going back about two years, paged within a window
/// while Binance answers full pages.
async fn history(client: &BinanceClient, kind: History) -> laravel::Result<Vec<Value>> {
    let now = laravel::now().timestamp();
    let mut records = Vec::new();
    let mut is_first = true;
    for window in 0..HISTORY_WINDOWS {
        let window_end = now - (window * HISTORY_WINDOW_DAYS * 24).hours();
        let window_start = window_end - (HISTORY_WINDOW_DAYS * 24).hours();
        let mut offset = 0;
        loop {
            if !is_first {
                sleep::seconds(THROTTLE_SECONDS).await;
            }
            is_first = false;
            let page = client
                .history(kind, millis(window_start), millis(window_end), offset)
                .await?;
            if !loose_casts::bool(&page) {
                break;
            }
            let page = each(&page)?;
            let count = page.len();
            records.extend(page);
            offset += count;
            if count < HISTORY_PAGE_SIZE {
                break;
            }
        }
    }

    Ok(records)
}

/// The completed records of a history (status 1 for a deposit, 6 for a withdrawal) in the target
/// currency, each converted on its day; stablecoins count as dollars.
async fn completed_total(
    records: &[Value],
    kind: History,
    currency: &str,
    rates: &mut CurrencyApi,
) -> laravel::Result<f64> {
    let completed = if kind == History::Deposits { 1 } else { 6 };
    let mut total = 0.0;
    for record in records {
        let status = present(record, "status").map_or(Some(-1), strict_int);
        let transfer_type = present(record, "transferType").map_or(Some(0), strict_int);
        let amount = present(record, "amount").map_or(0.0, loose_casts::float);
        let coin = present(record, "coin")
            .and_then(loose_casts::string)
            .unwrap_or_default();
        if status != Some(completed) || transfer_type == Some(1) || amount <= 0.0 {
            continue;
        }
        let date = record_date(record, kind)?;
        let coin = if USD_STABLECOINS.contains(&coin.as_str()) {
            "USD".to_owned()
        } else {
            coin
        };
        total += if coin.to_uppercase() == currency {
            amount
        } else {
            rates.convert(&coin, currency, amount, &date.to_string()).await?
        };
    }

    Ok(total)
}

/// The day of a record: a deposit's `insertTime` (or `completeTime`) in milliseconds, a
/// withdrawal's `completeTime` (or `applyTime`) as text, today without one.
fn record_date(record: &Value, kind: History) -> laravel::Result<Date> {
    let truthy = |field: &str| present(record, field).filter(|value| loose_casts::bool(value));
    match kind {
        History::Deposits => {
            if let Some(time) = present(record, "insertTime")
                .or_else(|| present(record, "completeTime"))
                .filter(|time| loose_casts::bool(time))
            {
                return date_of_millis(time);
            }
        }
        History::Withdrawals => {
            if let Some(time) = truthy("completeTime").or_else(|| truthy("applyTime")) {
                return parsed_date(time);
            }
        }
    }

    Ok(laravel::now().date())
}

/// The day of a timestamp as Binance writes them, `Y-m-d H:i:s`.
fn parsed_date(value: &Value) -> laravel::Result<Date> {
    let text = loose_casts::string(value).unwrap_or_default();
    if let Ok(datetime) = text.parse::<DateTime>() {
        return Ok(datetime.date());
    }

    Ok(text.parse::<Date>()?)
}

/// What one asset is worth in the target currency: Binance's own pairs first, then through the
/// dollar, then the rate provider; nothing when none of them prices it.
async fn in_fiat(
    asset: &str,
    quantity: f64,
    prices: &HashMap<String, f64>,
    currency: &str,
    rates: &mut CurrencyApi,
) -> laravel::Result<f64> {
    if asset == currency {
        return Ok(quantity);
    }
    let quote = FIAT_QUOTE_MAP
        .iter()
        .find_map(|(fiat, quote)| (*fiat == currency).then_some(*quote));
    if let Some(value) = quote.and_then(|quote| through_pairs(asset, quantity, prices, currency, quote)) {
        return Ok(value);
    }

    let today = laravel::now().date().to_string();
    if let Some(dollars) = in_dollars(asset, quantity, prices, rates).await? {
        if currency == "USD" {
            return Ok(dollars);
        }
        return rates.convert("USD", currency, dollars, &today).await;
    }
    let converted = rates.convert(asset, currency, quantity, &today).await?;
    if converted > 0.0 {
        return Ok(converted);
    }
    tracing::warn!(
        asset,
        target_currency = currency,
        "Could not convert Binance asset to fiat"
    );

    Ok(0.0)
}

/// An asset's value from Binance's pairs: dollar stablecoins 1:1 for USD, the direct pair, or the
/// USDT pair divided by the fiat's own USDT pair.
fn through_pairs(
    asset: &str,
    quantity: f64,
    prices: &HashMap<String, f64>,
    currency: &str,
    quote: &str,
) -> Option<f64> {
    if currency == "USD" && USD_STABLECOINS.contains(&asset) {
        return Some(quantity);
    }
    if let Some(price) = prices.get(&format!("{asset}{quote}")) {
        return Some(quantity * price);
    }
    let in_usdt = quantity * prices.get(&format!("{asset}USDT"))?;
    if quote == "USDT" {
        return Some(in_usdt);
    }

    prices
        .get(&format!("{quote}USDT"))
        .filter(|price| **price > 0.0)
        .map(|price| in_usdt / price)
}

/// An asset's value in dollars: 1:1 for the dollar and its stablecoins, its USDT pair, or the rate
/// provider.
async fn in_dollars(
    asset: &str,
    quantity: f64,
    prices: &HashMap<String, f64>,
    rates: &mut CurrencyApi,
) -> laravel::Result<Option<f64>> {
    if asset == "USD" || USD_STABLECOINS.contains(&asset) {
        return Ok(Some(quantity));
    }
    if let Some(price) = prices.get(&format!("{asset}USDT")) {
        return Ok(Some(quantity * price));
    }
    let converted = rates
        .convert(asset, "USD", quantity, &laravel::now().date().to_string())
        .await?;

    Ok((converted > 0.0).then_some(converted))
}

/// `symbol => price` of the ticker, a later pair overriding an earlier one of the same name.
fn price_map(ticker: &Value) -> laravel::Result<HashMap<String, f64>> {
    let mut prices = HashMap::new();
    for pair in each(ticker)? {
        let symbol = loose_casts::string(key(&pair, "symbol")?).unwrap_or_default();
        prices.insert(symbol, loose_casts::float(key(&pair, "price")?));
    }

    Ok(prices)
}

/// A field the answer must have: an error when it is missing, or when there is only text to look
/// in.
fn key<'a>(array: &'a Value, key: &str) -> laravel::Result<&'a Value> {
    if array.is_string() {
        return Err(BankingError::Malformed("Cannot access offset of type string on string".to_owned()).into());
    }
    array
        .get(key)
        .ok_or_else(|| laravel::Error::msg(format!("Undefined array key \"{key}\"")))
}

/// The value, unless it is missing or null.
pub(super) fn present<'a>(array: &'a Value, key: &str) -> Option<&'a Value> {
    array.get(key).filter(|value| !value.is_null())
}

/// A list's items or an object's values; anything else is an error.
pub(super) fn each(value: &Value) -> laravel::Result<Vec<Value>> {
    match value {
        Value::Array(values) => Ok(values.clone()),
        Value::Object(fields) => Ok(fields.values().cloned().collect()),
        other => Err(laravel::Error::msg(format!(
            "foreach() argument must be of type array|object, {} given",
            value_type(other)
        ))),
    }
}

/// The value when it is a JSON integer: a float or text never matches.
fn strict_int(value: &Value) -> Option<i64> {
    value.as_i64().filter(|_| value.is_i64() || value.is_u64())
}

/// The day of a timestamp in milliseconds, in UTC.
fn date_of_millis(time: &Value) -> laravel::Result<Date> {
    #[allow(clippy::cast_possible_truncation)]
    let micros = (loose_casts::float(time) * 1000.0).round() as i64;

    Ok(date_of(Timestamp::from_microsecond(micros)?))
}

pub(super) fn date_of(time: Timestamp) -> Date {
    time.to_zoned_datetime(TimeZone::UTC).date()
}

pub(super) fn start_of_day(date: Date) -> laravel::Result<Timestamp> {
    Ok(date
        .to_datetime(laravel::time::civil::time(0, 0, 0, 0))
        .to_zoned_datetime(TimeZone::UTC)?
        .timestamp())
}

/// The time in milliseconds: the microseconds rounded to the nearest millisecond.
fn millis(time: Timestamp) -> i64 {
    #[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
    let millis = (time.as_microsecond() as f64 / 1000.0).round() as i64;

    millis
}
