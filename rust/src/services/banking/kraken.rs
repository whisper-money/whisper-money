//! Kraken: `App\Services\Banking\KrakenClient`, the portfolio value and net invested amount of one
//! account (`KrakenBalanceSyncService`), and the run over a connection's accounts
//! (`Sync\KrakenSyncer`). The invested amount is walked from the ledger once, then kept up to date
//! from the entries after the connection's `ledger_synced_until`.

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use hmac::{Hmac, KeyInit, Mac};
use laravel::http::client::{PendingRequest, Response};
use laravel::time::Timestamp;
use laravel::time::tz::TimeZone;
use serde_json::{Value, json};
use sha2::{Digest, Sha256, Sha512};

use super::bitpanda::write_balance;
use super::wise::value_type;
use super::{BankingError, TransientFailure, transport};
use crate::enums::BankingProvider;
use crate::http::middleware::current_language;
use crate::locale::Translations;
use crate::models::{Account, AccountBalance, BankingConnection};
use crate::services::currency_api::CurrencyApi;
use crate::support::{loose_casts, money, sleep};

const BASE_URL: &str = "https://api.kraken.com";
const PROVIDER: BankingProvider = BankingProvider::Kraken;

/// The pauses before each retry of a rate-limited request: `RETRY_BACKOFF_MS`.
const RETRY_BACKOFF_SECONDS: [i64; 3] = [10, 30, 60];

/// Kraken's fixed Ledgers page size.
const LEDGER_PAGE_SIZE: usize = 50;

const PERMISSION_DENIED: &str = "EGeneral:Permission denied";
const AUTH_ERRORS: [&str; 3] = ["EAPI:Invalid key", "EAPI:Invalid signature", PERMISSION_DENIED];
const RATE_LIMIT_ERRORS: [&str; 2] = ["EAPI:Rate limit exceeded", "EGeneral:Too many requests"];

/// The last nonce handed out in this process: Kraken rejects one that doesn't increase.
static LAST_NONCE: Mutex<i64> = Mutex::new(0);

/// A client signing its requests with a user's Kraken API key and secret.
pub struct KrakenClient {
    api_key: String,
    api_secret: String,
}

impl KrakenClient {
    #[must_use]
    pub fn new(api_key: impl Into<String>, api_secret: impl Into<String>) -> Self {
        Self {
            api_key: api_key.into(),
            api_secret: api_secret.into(),
        }
    }

    /// Asset balances keyed by Kraken asset code (XXBT, ZEUR, DOT.S…): `getBalance()`. Needs the
    /// "Query Funds" permission.
    ///
    /// # Errors
    ///
    /// See [`Self::request`].
    pub async fn balance(&self) -> Result<Value, BankingError> {
        self.private_request("/0/private/Balance", &[]).await
    }

    /// Every ledger entry of one type after `after` (exclusive, unix seconds), walking all pages
    /// and keyed by entry id: `getLedgerEntries()`. Needs the "Query Ledger Entries" permission.
    ///
    /// # Errors
    ///
    /// See [`Self::request`]; PHP's type error for a `ledger` it can't add up.
    pub async fn ledger_entries(&self, kind: &str, after: Option<i64>) -> Result<Vec<(String, Value)>, BankingError> {
        let mut entries = Vec::new();
        let mut offset = 0;

        loop {
            let page = self.ledger_page(kind, after, offset).await?;
            let rows = keyed(page.get("ledger").unwrap_or(&Value::Null))?;
            let count = rows.len();
            union(&mut entries, rows);
            offset += count;
            let total = page.get("count").map_or(0.0, loose_casts::float);
            #[allow(clippy::cast_precision_loss)]
            if count != LEDGER_PAGE_SIZE || offset as f64 >= total.trunc() {
                break;
            }
        }

        Ok(entries)
    }

    /// The last traded price of every pair, keyed by pair name (XXBTZEUR, DOTEUR…):
    /// `getTickerPrices()`. A public endpoint, unsigned.
    ///
    /// # Errors
    ///
    /// See [`Self::request`]; PHP's warning for a pair without its last trade.
    pub async fn ticker_prices(&self) -> laravel::Result<HashMap<String, f64>> {
        let result = self.request(|| self.client().get("/0/public/Ticker")).await?;
        let mut prices = HashMap::new();
        for (pair, ticker) in keyed(&result)? {
            if !matches!(ticker, Value::Array(_) | Value::Object(_)) {
                // The `array $ticker` closure PHP maps the pairs with, named after its line.
                return Err(BankingError::Malformed(format!(
                    "App\\Services\\Banking\\KrakenClient::{{closure:App\\Services\\Banking\\KrakenClient::getTickerPrices():84}}(): Argument #1 ($ticker) must be of type array, {} given",
                    value_type(&ticker)
                ))
                .into());
            }
            let last = ticker
                .get("c")
                .ok_or_else(|| laravel::Error::msg("Undefined array key \"c\""))?;
            let price = last
                .get(0)
                .ok_or_else(|| laravel::Error::msg("Undefined array key 0"))?;
            prices.insert(pair, loose_casts::float(price));
        }

        Ok(prices)
    }

    /// Checks the key carries both permissions the sync needs, naming the one missing:
    /// `verifyPermissions()`. An invalid key still fails as the request it is.
    ///
    /// # Errors
    ///
    /// [`BankingError::MissingPermission`], or the request's own failure.
    pub async fn verify_permissions(&self) -> Result<(), BankingError> {
        required("Query Funds", self.balance().await)?;
        required("Query Ledger Entries", self.ledger_page("deposit", None, 0).await)?;

        Ok(())
    }

    async fn ledger_page(&self, kind: &str, after: Option<i64>, offset: usize) -> Result<Value, BankingError> {
        let mut params = vec![("type", kind.to_owned())];
        if let Some(after) = after {
            params.push(("start", after.to_string()));
        }
        params.push(("ofs", offset.to_string()));

        self.private_request("/0/private/Ledgers", &params).await
    }

    /// A signed POST. The body is signed again on every attempt, so each retry has a fresh nonce.
    async fn private_request(&self, path: &str, params: &[(&str, String)]) -> Result<Value, BankingError> {
        self.request(|| {
            let nonce = next_nonce();
            let mut body = format!("nonce={nonce}");
            for (key, value) in params {
                body.push_str(&format!("&{key}={}", urlencode(value)));
            }
            self.client()
                .header("API-Key", &self.api_key)
                .header("API-Sign", sign(path, nonce, &body, &self.api_secret))
                .body(body, "application/x-www-form-urlencoded")
                .post(path)
        })
        .await
    }

    /// A request with the 429 backoff, unwrapping Kraken's `result`. A rate limit Kraken reports
    /// inside a `200` is retried like one it answers with.
    ///
    /// # Errors
    ///
    /// The last failure, translated by [`transport::send`] or mapped from Kraken's `error` list;
    /// PHP's return type error for a `result` that isn't a list or an object.
    async fn request(&self, send: impl Fn() -> PendingRequest) -> Result<Value, BankingError> {
        let mut pauses = RETRY_BACKOFF_SECONDS.iter();
        let answer = loop {
            let attempt = match transport::send(PROVIDER, send(), Some(log_failure)).await {
                Ok(response) => answered(&response),
                Err(error) => Err(error),
            };
            match attempt {
                Err(error) if is_rate_limited(&error) => match pauses.next() {
                    Some(seconds) => sleep::seconds(*seconds).await,
                    None => return Err(error),
                },
                attempt => break attempt?,
            }
        };

        match answer {
            Value::Null => Ok(json!([])),
            body @ (Value::Array(_) | Value::Object(_)) => Ok(body),
            other => Err(BankingError::Malformed(format!(
                "App\\Services\\Banking\\KrakenClient::request(): Return value must be of type array, {} returned",
                value_type(&other)
            ))),
        }
    }

    fn client(&self) -> PendingRequest {
        transport::client(BASE_URL).accept_json()
    }
}

/// A successful answer's `result`, or the failure its `error` list reports.
fn answered(response: &Response) -> Result<Value, BankingError> {
    let body = response.json::<Value>().unwrap_or(Value::Null);
    let field = |key: &str| match &body {
        Value::Object(fields) => fields.get(key).cloned().unwrap_or(Value::Null),
        _ => Value::Null,
    };
    throw_for_errors(&field("error"))?;

    Ok(field("result"))
}

/// Kraken answers most failures with a `200` and an `error` list, mapped onto the statuses the
/// sync job acts on: auth → 401, rate limit → 429 (retried), outages → transient, the rest → 400.
fn throw_for_errors(errors: &Value) -> Result<(), BankingError> {
    let listed: Vec<(String, String)> = match errors {
        Value::Null => return Ok(()),
        Value::Array(items) => items
            .iter()
            .enumerate()
            .map(|(index, item)| (index.to_string(), loose_casts::string(item).unwrap_or_default()))
            .collect(),
        Value::Object(items) => items
            .iter()
            .map(|(key, item)| (key.clone(), loose_casts::string(item).unwrap_or_default()))
            .collect(),
        // TODO: PHP's own `TypeError` here is raised inside `retry()`, whose `when:` closure
        // only takes an `Exception` and fails on it; neither message is worth copying.
        other => {
            return Err(BankingError::Malformed(format!(
                "App\\Services\\Banking\\KrakenClient::throwForErrors(): Argument #1 ($errors) must be of type array, {} given",
                value_type(other)
            )));
        }
    };
    if listed.is_empty() {
        return Ok(());
    }
    let errors: Vec<&str> = listed.iter().map(|(_, error)| error.as_str()).collect();
    let message = errors.join("; ");
    tracing::warn!(?errors, "Kraken API error");

    let any_of = |known: &[&str]| errors.iter().any(|error| known.contains(error));
    if any_of(&RATE_LIMIT_ERRORS) {
        return Err(BankingError::Raised {
            status: 429,
            body: message,
        });
    }
    if any_of(&AUTH_ERRORS) {
        return Err(BankingError::Raised {
            status: 401,
            body: message,
        });
    }
    if errors
        .iter()
        .any(|error| error.starts_with("EService:") || *error == "EGeneral:Internal error")
    {
        let first = listed
            .iter()
            .find(|(key, _)| key == "0")
            .map(|(_, error)| error.clone())
            .ok_or_else(|| BankingError::Configuration("Undefined array key 0".to_owned()))?;
        return Err(BankingError::Transient(TransientFailure {
            message: format!("Kraken could not serve the request right now: {message}"),
            provider: Some(transport::provider_value(PROVIDER)),
            status_code: None,
            provider_code: Some(first),
            operation: None,
            response: None,
        }));
    }

    Err(BankingError::Raised {
        status: 400,
        body: message,
    })
}

/// A `RequestException` over a 429, sent or made up: what `retry(..., when:)` waits out.
pub(super) fn is_rate_limited(error: &BankingError) -> bool {
    !error.is_transient() && error.failed_reply().is_some_and(|reply| reply.status() == 429)
}

/// `requirePermission()`: a refusal naming the missing permission becomes one the user reads.
fn required(permission: &str, checked: Result<Value, BankingError>) -> Result<(), BankingError> {
    match checked {
        Ok(_) => Ok(()),
        Err(error)
            if !error.is_transient()
                && error
                    .failed_reply()
                    .is_some_and(|reply| reply.text().contains(PERMISSION_DENIED)) =>
        {
            Err(BankingError::MissingPermission(
                Translations::of(&current_language()).line_with(
                    "Your Kraken API key is missing the \":permission\" permission. Enable it and try again.",
                    &[("permission", permission)],
                ),
            ))
        }
        Err(error) => Err(error),
    }
}

/// The entries of a PHP array decoded from JSON, keyed as PHP keys them.
fn keyed(value: &Value) -> Result<Vec<(String, Value)>, BankingError> {
    match value {
        Value::Null => Ok(Vec::new()),
        Value::Array(items) => Ok(items
            .iter()
            .enumerate()
            .map(|(index, item)| (index.to_string(), item.clone()))
            .collect()),
        Value::Object(items) => Ok(items.iter().map(|(key, item)| (key.clone(), item.clone())).collect()),
        other => Err(BankingError::Malformed(format!(
            "Unsupported operand types: array + {}",
            value_type(other)
        ))),
    }
}

/// PHP's `$entries += $rows`: the rows whose keys aren't there yet.
fn union(entries: &mut Vec<(String, Value)>, rows: Vec<(String, Value)>) {
    let mut seen: HashSet<String> = entries.iter().map(|(key, _)| key.clone()).collect();
    for (key, row) in rows {
        if seen.insert(key.clone()) {
            entries.push((key, row));
        }
    }
}

/// Microseconds since the epoch, bumped when two requests land in the same one.
#[expect(clippy::disallowed_methods, reason = "a nonce follows the wall clock")]
fn next_nonce() -> i64 {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| i64::try_from(elapsed.as_micros()).unwrap_or(i64::MAX));
    let mut last = LAST_NONCE.lock().unwrap_or_else(PoisonError::into_inner);
    *last = (*last + 1).max(now);

    *last
}

/// `API-Sign = base64(HMAC-SHA512(path . SHA256(nonce . body), base64_decode(secret)))`.
#[must_use]
pub fn sign(path: &str, nonce: i64, body: &str, secret: &str) -> String {
    let digest = Sha256::digest(format!("{nonce}{body}").as_bytes());
    let mut mac =
        Hmac::<Sha512>::new_from_slice(&lenient_base64_decode(secret)).expect("HMAC takes a key of any length");
    mac.update(path.as_bytes());
    mac.update(&digest);

    STANDARD.encode(mac.finalize().into_bytes())
}

/// PHP's lenient `base64_decode()`: characters outside the alphabet, padding included, are skipped,
/// and a trailing group too short for a byte is dropped.
fn lenient_base64_decode(encoded: &str) -> Vec<u8> {
    let mut decoded = Vec::with_capacity(encoded.len() * 3 / 4);
    let (mut bits, mut buffered) = (0u32, 0u32);
    for byte in encoded.bytes() {
        let sextet = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => continue,
        };
        bits = (bits << 6) | u32::from(sextet);
        buffered += 6;
        if buffered >= 8 {
            buffered -= 8;
            decoded.push(u8::try_from((bits >> buffered) & 0xff).unwrap_or_default());
        }
    }

    decoded
}

/// `http_build_query()`'s encoding of a value: RFC 1738, spaces as `+`.
pub(super) fn urlencode(value: &str) -> String {
    value
        .bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' => (byte as char).to_string(),
            b' ' => "+".to_owned(),
            other => format!("%{other:02X}"),
        })
        .collect()
}

fn log_failure(response: &Response) {
    transport::log_failure("Kraken", response);
}

/// Syncs the portfolio of every account of a Kraken connection. Its sync log carries no metadata.
///
/// # Errors
///
/// An account's sync failing.
pub async fn sync(connection: &BankingConnection, is_first_sync: bool) -> laravel::Result<Value> {
    let api_key = connection.api_token.as_ref().map(|key| key.as_str().to_owned());
    let api_secret = connection.api_secret.as_ref().map(|secret| secret.as_str().to_owned());
    let client = KrakenClient::new(api_key.unwrap_or_default(), api_secret.unwrap_or_default());
    let mut rates = CurrencyApi::default();
    // PHP updates the connection it holds, so an account sees the cursor the one before it stored.
    let mut connection = connection.clone();
    let accounts = connection.accounts().order_by(Account::id).get().await?;
    for account in &accounts {
        sync_account(&mut connection, account, &client, &mut rates, is_first_sync).await?;
    }

    Ok(json!([]))
}

/// Records today's portfolio value of an account and its net invested amount, and stores the
/// ledger cursor on the connection. An account without an external id is left alone.
///
/// # Errors
///
/// The provider failing, or a payload PHP's types refuse.
pub async fn sync_account(
    connection: &mut BankingConnection,
    account: &Account,
    client: &KrakenClient,
    rates: &mut CurrencyApi,
    is_first_sync: bool,
) -> laravel::Result<()> {
    if !loose_casts::bool(&json!(account.external_account_id)) {
        return Ok(());
    }
    let currency = account.currency_code.to_uppercase();
    let ticker = client.ticker_prices().await?;
    let balance = portfolio_value(&client.balance().await?, &ticker, &currency, rates).await?;
    let cursor = if is_first_sync {
        None
    } else {
        connection.ledger_synced_until
    };
    let (invested, cursor) = invested_amount(account, client, &ticker, &currency, rates, cursor).await?;

    write_balance(account, balance, invested).await?;
    // New credentials start the ledger over: the old ones' cursor must not come back.
    connection
        .unless_superseded(async |current| {
            current.update().ledger_synced_until(cursor).await?;
            Ok(())
        })
        .await?;

    Ok(())
}

/// Kraken's asset code without its staking or earn suffix (DOT.S, XBT.M, USD.HOLD…) or legacy
/// prefix, so every variant of one asset is priced as that asset.
fn normalized(asset: &str) -> String {
    let base = asset.split('.').next().unwrap_or_default().to_uppercase();
    let plain = match base.as_str() {
        "XXBT" => "XBT",
        "XETH" | "ETH2" => "ETH",
        "XXDG" => "XDG",
        "XLTC" => "LTC",
        "XXRP" => "XRP",
        "XXLM" => "XLM",
        "XETC" => "ETC",
        "XZEC" => "ZEC",
        "XXMR" => "XMR",
        "XMLN" => "MLN",
        "XREP" => "REP",
        "ZEUR" => "EUR",
        "ZUSD" => "USD",
        "ZGBP" => "GBP",
        "ZCAD" => "CAD",
        "ZJPY" => "JPY",
        "ZAUD" => "AUD",
        _ => return base,
    };

    plain.to_owned()
}

/// The code the rate provider knows an asset under.
fn converter_code(asset: &str) -> &str {
    match asset {
        "XBT" => "BTC",
        "XDG" => "DOGE",
        other => other,
    }
}

async fn portfolio_value(
    balances: &Value,
    ticker: &HashMap<String, f64>,
    currency: &str,
    rates: &mut CurrencyApi,
) -> laravel::Result<i64> {
    let mut total = 0.0;
    for (asset, quantity) in keyed(balances)? {
        let quantity = loose_casts::float(&quantity);
        if quantity <= 0.0 {
            continue;
        }
        match value_today(&normalized(&asset), quantity, ticker, currency, rates).await? {
            Some(value) => total += value,
            None => tracing::warn!(asset, target_currency = currency, "Kraken asset could not be priced"),
        }
    }

    Ok(money::to_minor(total, currency))
}

/// The net invested amount (deposits less withdrawals, fiat and crypto) and the cursor to store.
/// Without an earlier invested amount to add to, the whole ledger is walked.
async fn invested_amount(
    account: &Account,
    client: &KrakenClient,
    ticker: &HashMap<String, f64>,
    currency: &str,
    rates: &mut CurrencyApi,
    cursor: Option<Timestamp>,
) -> laravel::Result<(Option<i64>, Option<Timestamp>)> {
    let previous = match cursor {
        Some(_) => last_invested_amount(account).await?,
        None => None,
    };
    let cursor = previous.and(cursor);

    let mut entries = Vec::new();
    for kind in ["deposit", "withdrawal"] {
        let rows = client
            .ledger_entries(kind, cursor.map(|cursor| cursor.as_second()))
            .await?;
        union(&mut entries, rows);
    }
    if entries.is_empty() {
        return Ok((previous, cursor));
    }

    let mut delta = 0.0;
    let mut latest = cursor.map_or(0, |cursor| cursor.as_second());
    for (_, entry) in &entries {
        delta += value_on_date(entry, ticker, currency, rates).await?;
        let time = loose_casts::float(entry_field(entry, "time")?);
        #[allow(clippy::cast_possible_truncation)]
        let time = time.ceil() as i64;
        latest = latest.max(time);
    }

    Ok((
        Some(previous.unwrap_or(0) + money::to_minor(delta, currency)),
        Some(Timestamp::from_second(latest)?),
    ))
}

/// A ledger entry's signed amount in the target currency on the day it happened, or at today's
/// Kraken price when the rate provider can't price the asset that day.
async fn value_on_date(
    entry: &Value,
    ticker: &HashMap<String, f64>,
    currency: &str,
    rates: &mut CurrencyApi,
) -> laravel::Result<f64> {
    let asset = normalized(&loose_casts::string(entry_field(entry, "asset")?).unwrap_or_default());
    let amount = loose_casts::float(entry_field(entry, "amount")?);
    let time = loose_casts::float(entry_field(entry, "time")?);
    #[allow(clippy::cast_possible_truncation)]
    let date = Timestamp::from_microsecond((time * 1_000_000.0).trunc() as i64)?
        .to_zoned_datetime(TimeZone::UTC)
        .date()
        .to_string();

    let value = rates.convert(converter_code(&asset), currency, amount, &date).await?;
    if value != 0.0 || amount == 0.0 {
        return Ok(value);
    }
    tracing::info!(asset, date, "Kraken ledger entry priced at today's price");

    Ok(value_today(&asset, amount, ticker, currency, rates)
        .await?
        .unwrap_or(0.0))
}

/// A quantity of an asset in the target currency: Kraken's own pair first, then through its USD
/// pair, then the rate provider. `None` when nothing prices it.
async fn value_today(
    asset: &str,
    quantity: f64,
    ticker: &HashMap<String, f64>,
    currency: &str,
    rates: &mut CurrencyApi,
) -> laravel::Result<Option<f64>> {
    if asset == currency {
        return Ok(Some(quantity));
    }
    if let Some(price) = ticker_price(ticker, asset, currency) {
        return Ok(Some(quantity * price));
    }
    let usd_price = if asset == "USD" {
        Some(1.0)
    } else {
        ticker_price(ticker, asset, "USD")
    };
    let today = laravel::now().date().to_string();
    let value = match usd_price {
        Some(usd_price) => rates.convert("USD", currency, quantity * usd_price, &today).await?,
        None => rates.convert(converter_code(asset), currency, quantity, &today).await?,
    };

    Ok((value != 0.0).then_some(value))
}

/// Kraken names pairs both ways: legacy `XXBTZEUR` and plain `DOTEUR`.
fn ticker_price(ticker: &HashMap<String, f64>, asset: &str, quote: &str) -> Option<f64> {
    [asset.to_owned(), format!("X{asset}")].iter().find_map(|base| {
        [quote.to_owned(), format!("Z{quote}")]
            .iter()
            .find_map(|quote| ticker.get(&format!("{base}{quote}")).copied())
    })
}

/// `$entry[$key]`, whose absence PHP warns about.
fn entry_field<'a>(entry: &'a Value, key: &str) -> laravel::Result<&'a Value> {
    entry
        .get(key)
        .ok_or_else(|| laravel::Error::msg(format!("Undefined array key \"{key}\"")))
}

/// The latest invested amount recorded for the account.
pub(super) async fn last_invested_amount(account: &Account) -> laravel::Result<Option<i64>> {
    Ok(AccountBalance::query()
        .filter(AccountBalance::account_id.eq(account.id) & AccountBalance::invested_amount.is_not_null())
        .order_by(AccountBalance::balance_date.desc())
        .first()
        .await?
        .and_then(|balance| balance.invested_amount))
}
