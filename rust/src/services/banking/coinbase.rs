//! A Coinbase brokerage as one portfolio in its account's currency, every wallet (crypto and fiat)
//! valued at Coinbase's best bid and ask today, and the current holdings valued at each month's
//! daily close for the year before.
//!
//! Every request carries a CDP JWT signed with the user's key, built afresh on each attempt:
//! ES256 when the key name is an `organizations/{org}/apiKeys/{id}` path (a PEM EC key), EdDSA
//! otherwise (a base64 Ed25519 secret). A 429 is retried after 10, 30 and 60 seconds.

use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use indexmap::IndexMap;
use laravel::http::client::Response;
use laravel::time::civil::Date;
use laravel::time::{Timestamp, ToSpan};
use ring::rand::{SecureRandom, SystemRandom};
use ring::signature::{self, EcdsaKeyPair, Ed25519KeyPair, KeyPair as _};
use serde_json::{Value, json};

use super::binance::{date_of, each, present, retrying_for, start_of_day};
use super::bitpanda::{write_balance, write_balance_on};
use super::wise::value_type;
use super::{BankingError, Synced, transport};
use crate::enums::BankingProvider;
use crate::models::{Account, AccountBalance, BankingConnection};
use crate::services::currency_api::CurrencyApi;
use crate::support::{json_encoding, loose_casts, money, strings};

const BASE_URL: &str = "https://api.coinbase.com";
const HOST: &str = "api.coinbase.com";
const PROVIDER: BankingProvider = BankingProvider::Coinbase;
const JWT_TTL_SECONDS: i64 = 120;

/// Stablecoins settle at their peg instead of being quoted: EURC is pegged to the euro.
const STABLECOIN_PEGS: [(&str, &str); 6] = [
    ("USDT", "USD"),
    ("USDC", "USD"),
    ("DAI", "USD"),
    ("PYUSD", "USD"),
    ("GUSD", "USD"),
    ("EURC", "EUR"),
];

/// The currencies taken for fiat; anything else is a crypto asset.
const FIATS: [&str; 19] = [
    "USD", "EUR", "GBP", "JPY", "AUD", "CAD", "CHF", "CNY", "NZD", "SEK", "NOK", "DKK", "BRL", "TRY", "MXN", "ZAR",
    "SGD", "HKD", "PLN",
];

const USD: &str = "USD";
/// What a missing list reads as.
const NO_ITEMS: Value = Value::Array(Vec::new());
const HISTORICAL_MONTHS: i64 = 12;
const CANDLE_WINDOW_DAYS: i64 = 300;

/// `prime256v1`, the curve of the EC keys Coinbase issues.
const P256: [u8; 10] = [0x06, 0x08, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07];

/// `id-ecPublicKey`.
const EC_PUBLIC_KEY: [u8; 9] = [0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01];

#[derive(Debug, Clone)]
pub struct CoinbaseClient {
    key_name: String,
    private_key: String,
}

impl CoinbaseClient {
    /// `key_name` is a CDP key path (`organizations/{org}/apiKeys/{id}`) or an Ed25519 key id;
    /// `private_key` its PEM EC key or base64 Ed25519 secret.
    #[must_use]
    pub fn new(key_name: impl Into<String>, private_key: impl Into<String>) -> Self {
        Self {
            key_name: key_name.into(),
            private_key: private_key.into(),
        }
    }

    /// One page of brokerage accounts (one per currency).
    ///
    /// # Errors
    ///
    /// The key failing to sign, the provider failing, or an answer that isn't an array.
    pub async fn accounts(&self, cursor: Option<&Value>, limit: i64) -> Result<Value, BankingError> {
        let mut params = vec![("limit".to_owned(), json!(limit))];
        if let Some(cursor) = cursor.filter(|cursor| !cursor.is_null() && *cursor != "") {
            params.push(("cursor".to_owned(), cursor.clone()));
        }

        self.signed("/api/v3/brokerage/accounts", &params).await
    }

    /// Every brokerage account, following the cursor while Coinbase says there is a next page.
    ///
    /// # Errors
    ///
    /// A page failing, or a page whose accounts aren't a list.
    pub async fn all_accounts(&self) -> laravel::Result<Vec<Value>> {
        let mut all = Vec::new();
        let mut cursor: Option<Value> = None;
        loop {
            let response = self.accounts(cursor.as_ref(), 250).await?;
            all.extend(each(present(&response, "accounts").unwrap_or(&NO_ITEMS))?);
            let has_next = present(&response, "has_next").is_some_and(loose_casts::bool);
            cursor = has_next.then(|| present(&response, "cursor").cloned()).flatten();
            if !cursor.as_ref().is_some_and(loose_casts::bool) {
                return Ok(all);
            }
        }
    }

    /// The best bid and ask of several products in one request.
    ///
    /// # Errors
    ///
    /// The key failing to sign, the provider failing, or an answer that isn't an array.
    pub async fn best_bid_ask(&self, product_ids: &[String]) -> Result<Value, BankingError> {
        let params = [("product_ids".to_owned(), json!(product_ids))];

        self.signed("/api/v3/brokerage/best_bid_ask", &params).await
    }

    /// A product's daily candles between two times, in seconds.
    ///
    /// # Errors
    ///
    /// The key failing to sign, the provider failing, or an answer that isn't an array.
    pub async fn product_candles(&self, product_id: &str, start: i64, end: i64) -> Result<Value, BankingError> {
        let params = [
            ("start".to_owned(), json!(start)),
            ("end".to_owned(), json!(end)),
            ("granularity".to_owned(), json!("ONE_DAY")),
        ];

        self.signed(&format!("/api/v3/brokerage/products/{product_id}/candles"), &params)
            .await
    }

    /// A signed request: a fresh JWT on every attempt, repeated keys without their indices.
    async fn signed(&self, path: &str, params: &[(String, Value)]) -> Result<Value, BankingError> {
        let mut url = path.to_owned();
        let query = http_build_query(params);
        if !query.is_empty() {
            url = format!("{url}?{query}");
        }
        let answer = retrying_for(
            PROVIDER,
            || {
                let jwt = self.jwt(path)?;
                Ok(transport::client(BASE_URL).token(jwt).accept_json().get(url.as_str()))
            },
            Some(log_failure),
        )
        .await?;

        match answer {
            Value::Array(_) | Value::Object(_) => Ok(answer),
            other => Err(BankingError::Malformed(format!(
                "App\\Services\\Banking\\CoinbaseClient::signedRequest(): Return value must be of type array, {} returned",
                value_type(&other)
            ))),
        }
    }

    /// The request's token: `sub`, `iss`, `nbf`, `exp` and `uri` claims, the key name as `kid` and
    /// a random nonce in the header.
    fn jwt(&self, path: &str) -> Result<String, BankingError> {
        let now = wall_clock_seconds();
        let mut nonce = [0_u8; 16];
        SystemRandom::new()
            .fill(&mut nonce)
            .map_err(|_| BankingError::Domain("random_bytes() failed".to_owned()))?;
        let algorithm = if self.key_name.starts_with("organizations/") {
            "ES256"
        } else {
            "EdDSA"
        };
        let header = json!({ "typ": "JWT", "nonce": hex::encode(nonce), "alg": algorithm, "kid": self.key_name });
        let payload = json!({
            "sub": self.key_name,
            "iss": "cdp",
            "nbf": now,
            "exp": now + JWT_TTL_SECONDS,
            "uri": format!("GET {HOST}{path}"),
        });
        let flags = json_encoding::Flags {
            unescaped_slashes: true,
            ..json_encoding::Flags::default()
        };
        let signing_input = format!(
            "{}.{}",
            URL_SAFE_NO_PAD.encode(json_encoding::encode_with(&header, flags)),
            URL_SAFE_NO_PAD.encode(json_encoding::encode_with(&payload, flags))
        );
        let signature = if algorithm == "ES256" {
            es256(&self.private_key, signing_input.as_bytes())?
        } else {
            eddsa(&self.private_key, signing_input.as_bytes())?
        };

        Ok(format!("{signing_input}.{}", URL_SAFE_NO_PAD.encode(signature)))
    }
}

/// The params as an RFC 3986 query string, with `[n]` dropped before each `=`, so a list goes out
/// as `key=a&key=b`.
fn http_build_query(params: &[(String, Value)]) -> String {
    fn pairs(key: &str, value: &Value, out: &mut Vec<String>) {
        match value {
            Value::Null => {}
            Value::Bool(flag) => out.push(format!("{key}={}", u8::from(*flag))),
            Value::Array(items) => {
                for (index, item) in items.iter().enumerate() {
                    pairs(&format!("{key}%5B{index}%5D"), item, out);
                }
            }
            Value::Object(fields) => {
                for (name, item) in fields {
                    pairs(&format!("{key}%5B{}%5D", strings::rawurlencode(name)), item, out);
                }
            }
            scalar => out.push(format!(
                "{key}={}",
                strings::rawurlencode(&loose_casts::string(scalar).unwrap_or_default())
            )),
        }
    }

    let mut out = Vec::new();
    for (key, value) in params {
        pairs(&strings::rawurlencode(key), value, &mut out);
    }
    let query = out.join("&");

    INDEX_BEFORE_EQUALS.replace_all(&query, "=").into_owned()
}

static INDEX_BEFORE_EQUALS: std::sync::LazyLock<regex::Regex> =
    std::sync::LazyLock::new(|| regex::Regex::new(r"%5B\d+%5D=").expect("a valid pattern"));

/// The wall clock, which a test's `app.travel(…)` doesn't move.
#[expect(clippy::disallowed_methods, reason = "the token is checked against the wall clock")]
fn wall_clock_seconds() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| i64::try_from(elapsed.as_secs()).unwrap_or(i64::MAX))
}

/// The ES256 signature of the message with the PEM's key, as `r || s`.
///
/// Only P-256 keys that carry their public key are read. Coinbase neither issues nor accepts a
/// P-384 or RSA key, or an EC key without its public half.
fn es256(pem: &str, message: &[u8]) -> Result<Vec<u8>, BankingError> {
    let unreadable = || BankingError::Domain("OpenSSL unable to validate key".to_owned());
    let rng = SystemRandom::new();
    let (label, der) = pem_private_key(pem).ok_or_else(unreadable)?;
    let pkcs8 = if label == "EC PRIVATE KEY" {
        pkcs8_of_sec1(&der)
    } else {
        der
    };
    let key = EcdsaKeyPair::from_pkcs8(&signature::ECDSA_P256_SHA256_FIXED_SIGNING, &pkcs8, &rng)
        .map_err(|_| unreadable())?;
    let signature = key
        .sign(&rng, message)
        .map_err(|_| BankingError::Domain("OpenSSL unable to sign data".to_owned()))?;

    Ok(signature.as_ref().to_vec())
}

/// The first `EC PRIVATE KEY` or `PRIVATE KEY` block of a PEM, decoded, as OpenSSL reads one: text
/// around it and whitespace inside it ignored, the end line naming the same label.
fn pem_private_key(pem: &str) -> Option<(&'static str, Vec<u8>)> {
    let mut lines = pem.split('\n').map(|line| line.trim_end_matches('\r'));
    while let Some(line) = lines.next() {
        let Some(label) = line
            .strip_prefix("-----BEGIN ")
            .and_then(|rest| rest.strip_suffix("-----"))
        else {
            continue;
        };
        let label = match label {
            "EC PRIVATE KEY" => "EC PRIVATE KEY",
            "PRIVATE KEY" => "PRIVATE KEY",
            _ => return None,
        };
        let end = format!("-----END {label}-----");
        let mut body = String::new();
        for line in lines.by_ref() {
            if line == end {
                let body: String = body.chars().filter(|char| !char.is_ascii_whitespace()).collect();
                return STANDARD.decode(body).ok().map(|der| (label, der));
            }
            if line.starts_with("-----") {
                return None;
            }
            body.push_str(line);
        }
        return None;
    }

    None
}

/// A SEC1 `ECPrivateKey` wrapped as a P-256 PKCS#8 `PrivateKeyInfo`.
fn pkcs8_of_sec1(sec1: &[u8]) -> Vec<u8> {
    let algorithm = der(0x30, &[EC_PUBLIC_KEY.as_slice(), P256.as_slice()].concat());
    let body = [&[0x02, 0x01, 0x00][..], &algorithm, &der(0x04, sec1)].concat();

    der(0x30, &body)
}

fn der(tag: u8, content: &[u8]) -> Vec<u8> {
    let length = content.len();
    let mut out = vec![tag];
    if length < 0x80 {
        out.push(u8::try_from(length).unwrap_or_default());
    } else {
        let bytes: Vec<u8> = length.to_be_bytes().into_iter().skip_while(|byte| *byte == 0).collect();
        out.push(0x80 | u8::try_from(bytes.len()).unwrap_or_default());
        out.extend(bytes);
    }
    out.extend_from_slice(content);

    out
}

/// The EdDSA signature of the message. The last non-empty line of the key, base64-decoded with
/// anything outside the alphabet skipped, must be libsodium's 64-byte secret key.
///
/// The signature comes from the first 32 bytes (the seed); libsodium also hashes in the other 32
/// as the public key without checking them, which a key Coinbase issues always matches.
fn eddsa(key: &str, message: &[u8]) -> Result<Vec<u8>, BankingError> {
    let line = key
        .split('\n')
        .rfind(|line| !line.is_empty() && *line != "0")
        .unwrap_or_default();
    let secret = lenient_base64_decode(&line.replace('-', "+").replace('_', "/"));
    if secret.is_empty() {
        return Err(BankingError::Domain("Key cannot be empty string".to_owned()));
    }
    if secret.len() != 64 {
        return Err(BankingError::Domain(
            "sodium_crypto_sign_detached(): Argument #2 ($secret_key) must be SODIUM_CRYPTO_SIGN_SECRETKEYBYTES bytes long"
                .to_owned(),
        ));
    }
    let pair = Ed25519KeyPair::from_seed_unchecked(&secret[..32])
        .map_err(|_| BankingError::Domain("OpenSSL unable to sign data".to_owned()))?;
    debug_assert_eq!(pair.public_key().as_ref().len(), 32);

    Ok(pair.sign(message).as_ref().to_vec())
}

/// Decodes base64 leniently: characters outside the alphabet (padding included) are skipped, and a
/// last group of one character dropped.
#[must_use]
pub fn lenient_base64_decode(input: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let (mut bits, mut count) = (0_u32, 0_u32);
    for byte in input.bytes() {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => continue,
        };
        bits = (bits << 6) | u32::from(value);
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push(u8::try_from((bits >> count) & 0xff).unwrap_or_default());
        }
    }

    out
}

fn log_failure(response: &Response) {
    transport::log_failure("Coinbase", response);
}

/// Syncs every account of the connection, with a year of monthly history on a first sync or when it
/// is missing. Its sync log carries no metadata.
///
/// # Errors
///
/// An account's sync failing.
pub async fn sync(connection: &BankingConnection, is_first_sync: bool) -> laravel::Result<Synced> {
    let client = client_of(connection);
    let mut rates = CurrencyApi::default();
    let accounts = connection.accounts().order_by(Account::id).get().await?;
    let mut balances_given = Vec::new();
    for account in &accounts {
        if sync_account(account, &client, &mut rates, is_first_sync, true).await? {
            balances_given.push(account.id);
        }
    }

    Ok(Synced::balances(balances_given))
}

/// The client of a connection's stored key name and private key.
#[must_use]
pub fn client_of(connection: &BankingConnection) -> CoinbaseClient {
    let key_name = connection.api_token.as_ref().map(|key| key.as_str().to_owned());
    let private_key = connection.api_secret.as_ref().map(|secret| secret.as_str().to_owned());

    CoinbaseClient::new(key_name.unwrap_or_default(), private_key.unwrap_or_default())
}

/// Syncs one account: today's value, after the monthly history on a first sync (or, when
/// `backfill_missing_history`, when no balance goes back a year). An account without an external
/// id, or a Coinbase without accounts, is left alone. Returns whether today's value was recorded.
///
/// # Errors
///
/// The provider failing, or a payload of an unexpected shape.
pub async fn sync_account(
    account: &Account,
    client: &CoinbaseClient,
    rates: &mut CurrencyApi,
    is_first_sync: bool,
    backfill_missing_history: bool,
) -> laravel::Result<bool> {
    if !loose_casts::bool(&json!(account.external_account_id)) {
        return Ok(false);
    }
    let wallets = client.all_accounts().await?;
    if wallets.is_empty() {
        return Ok(false);
    }
    if is_first_sync || (backfill_missing_history && needs_historical_backfill(account).await?) {
        sync_historical_balances(account, client, rates, &wallets).await?;
    }

    sync_current_balance(account, client, rates, &wallets).await?;

    Ok(true)
}

/// Today's value of every wallet in the account's currency: fiat converted, crypto at Coinbase's
/// best bid and ask (through USD when Coinbase doesn't quote the pair), stablecoins at their peg.
///
/// # Errors
///
/// A rate lookup failing, or a payload of an unexpected shape.
pub async fn sync_current_balance(
    account: &Account,
    client: &CoinbaseClient,
    rates: &mut CurrencyApi,
    wallets: &[Value],
) -> laravel::Result<()> {
    let currency = account.currency_code.to_ascii_uppercase();
    let today = laravel::now().date().to_string();
    let (fiats, cryptos) = partitioned(wallets)?;
    let mut fiat_total = 0.0;
    for (fiat, balance) in &fiats {
        fiat_total += rates.convert(fiat, &currency, *balance, &today).await?;
    }
    let prices = price_map(client, rates, &cryptos, &currency, &today).await?;

    let mut crypto_total = 0.0;
    for (asset, quantity) in &cryptos {
        if let Some(peg) = peg_of(asset) {
            crypto_total += rates.convert(peg, &currency, *quantity, &today).await?;
            continue;
        }
        if let Some(price) = prices.get(asset) {
            crypto_total += quantity * price;
            continue;
        }
        let converted = rates.convert(asset, &currency, *quantity, &today).await?;
        if converted > 0.0 {
            crypto_total += converted;
            continue;
        }
        tracing::warn!(
            asset,
            target_currency = currency,
            quantity,
            "Could not price Coinbase asset"
        );
    }

    write_balance(account, money::to_minor(fiat_total + crypto_total, &currency), None).await
}

/// One balance a month for the past year (each the same day of the month), the current holdings
/// valued at that day's close; a day worth nothing is left alone.
///
/// # Errors
///
/// A rate lookup failing, or a payload of an unexpected shape.
pub async fn sync_historical_balances(
    account: &Account,
    client: &CoinbaseClient,
    rates: &mut CurrencyApi,
    wallets: &[Value],
) -> laravel::Result<()> {
    let currency = account.currency_code.to_ascii_uppercase();
    let dates = historical_dates()?;
    let (first, last) = (dates[0], dates[dates.len() - 1]);
    let (fiats, cryptos) = partitioned(wallets)?;

    let mut history: IndexMap<String, IndexMap<String, f64>> = IndexMap::new();
    for asset in cryptos.keys().filter(|asset| peg_of(asset).is_none()) {
        let prices = historical_prices(client, rates, asset, &currency, first, last).await?;
        history.insert(asset.clone(), prices);
    }

    let mut synced = 0;
    for date in dates {
        let day = date.to_string();
        let mut total = 0.0;
        for (fiat, amount) in &fiats {
            total += rates.convert(fiat, &currency, *amount, &day).await?;
        }
        let mut crypto_total = 0.0;
        for (asset, quantity) in &cryptos {
            if let Some(peg) = peg_of(asset) {
                crypto_total += rates.convert(peg, &currency, *quantity, &day).await?;
            } else if let Some(price) = history.get(asset).and_then(|prices| prices.get(&day)) {
                crypto_total += quantity * price;
            } else {
                crypto_total += rates.convert(asset, &currency, *quantity, &day).await?;
            }
        }
        total += crypto_total;
        if total <= 0.0 {
            continue;
        }
        write_balance_on(account, date, money::to_minor(total, &currency), None).await?;
        synced += 1;
    }
    tracing::info!(account_id = %account.id, days_synced = synced, currency, "Synced Coinbase historical balances");

    Ok(())
}

/// No balance on or before the day a year ago.
async fn needs_historical_backfill(account: &Account) -> laravel::Result<bool> {
    let start = historical_dates()?[0];
    let found = AccountBalance::query()
        .filter(AccountBalance::account_id.eq(account.id) & AccountBalance::balance_date.le(start))
        .first()
        .await?;

    Ok(found.is_none())
}

/// The same day of each of the twelve past months, oldest first, clamped to a shorter month's end.
fn historical_dates() -> laravel::Result<Vec<Date>> {
    let today = laravel::now().date();

    (1..=HISTORICAL_MONTHS)
        .rev()
        .map(|months| Ok(today.checked_sub(months.months())?))
        .collect()
}

/// Positive balances (available plus on hold) summed per currency, fiat apart from crypto.
type Holdings = IndexMap<String, f64>;

fn partitioned(wallets: &[Value]) -> laravel::Result<(Holdings, Holdings)> {
    let (mut fiats, mut cryptos) = (Holdings::new(), Holdings::new());
    for wallet in wallets {
        let currency = present(wallet, "currency").unwrap_or(&Value::Null);
        let Some(currency) = loose_casts::string(currency) else {
            return Err(BankingError::Malformed(format!(
                "strtoupper(): Argument #1 ($string) must be of type string, {} given",
                value_type(currency)
            ))
            .into());
        };
        let currency = currency.to_ascii_uppercase();
        let amount = |field: &str| {
            loose_casts::float(
                present(wallet, field)
                    .and_then(|amount| present(amount, "value"))
                    .unwrap_or(&Value::Null),
            )
        };
        let balance = amount("available_balance") + amount("hold");
        if currency.is_empty() || balance <= 0.0 {
            continue;
        }
        let holdings = if FIATS.contains(&currency.as_str()) {
            &mut fiats
        } else {
            &mut cryptos
        };
        *holdings.entry(currency).or_default() += balance;
    }

    Ok((fiats, cryptos))
}

fn peg_of(asset: &str) -> Option<&'static str> {
    STABLECOIN_PEGS
        .iter()
        .find(|(coin, _)| *coin == asset)
        .map(|(_, peg)| *peg)
}

/// Each non-stablecoin asset's price in the account's currency, the assets Coinbase doesn't quote
/// in it priced in USD and converted.
async fn price_map(
    client: &CoinbaseClient,
    rates: &mut CurrencyApi,
    cryptos: &Holdings,
    currency: &str,
    today: &str,
) -> laravel::Result<IndexMap<String, f64>> {
    let assets: Vec<String> = cryptos
        .keys()
        .filter(|asset| peg_of(asset).is_none())
        .cloned()
        .collect();
    if assets.is_empty() {
        return Ok(IndexMap::new());
    }
    let mut map = best_bid_ask_prices(client, &assets, currency).await?;
    if currency == USD {
        return Ok(map);
    }
    let missing: Vec<String> = assets.into_iter().filter(|asset| !map.contains_key(asset)).collect();
    if missing.is_empty() {
        return Ok(map);
    }
    for (asset, usd_price) in best_bid_ask_prices(client, &missing, USD).await? {
        let price = rates.convert(USD, currency, usd_price, today).await?;
        if price > 0.0 {
            map.insert(asset, price);
        }
    }

    Ok(map)
}

/// The assets' prices: the whole batch, or, when Coinbase refused it over one product id it doesn't
/// list (a 4xx other than a 429), one asset at a time. Any other failure prices nothing.
async fn best_bid_ask_prices(
    client: &CoinbaseClient,
    assets: &[String],
    quote: &str,
) -> laravel::Result<IndexMap<String, f64>> {
    let product_ids: Vec<String> = assets.iter().map(|asset| format!("{asset}-{quote}")).collect();
    let response = match client.best_bid_ask(&product_ids).await {
        Ok(response) => response,
        Err(error) if transport::is_rate_limit_not_waited_out(&error) => return Err(error.into()),
        Err(error) => {
            tracing::warn!(quote_currency = quote, error = %error, "Coinbase best_bid_ask failed");
            let rejected = error
                .failed_reply()
                .is_some_and(|reply| (400..500).contains(&reply.status()) && reply.status() != 429);
            if assets.len() > 1 && rejected && !error.is_transient() {
                let mut map = IndexMap::new();
                for asset in assets {
                    for (asset, price) in
                        Box::pin(best_bid_ask_prices(client, std::slice::from_ref(asset), quote)).await?
                    {
                        map.entry(asset).or_insert(price);
                    }
                }
                return Ok(map);
            }
            return Ok(IndexMap::new());
        }
    };

    pricebooks(&response)
}

/// The mid price of each book, or its one side.
fn pricebooks(response: &Value) -> laravel::Result<IndexMap<String, f64>> {
    let mut map = IndexMap::new();
    for book in each(present(response, "pricebooks").unwrap_or(&NO_ITEMS))? {
        // Only a missing id, or an empty text, is skipped; `false` reads as an empty asset.
        let product_id = match present(&book, "product_id") {
            None => continue,
            Some(id) if *id == "" => continue,
            Some(id) => id,
        };
        let Some(product_id) = loose_casts::string(product_id) else {
            return Err(BankingError::Malformed(
                "explode(): Argument #2 ($string) must be of type string, array given".to_owned(),
            )
            .into());
        };
        let side = |name: &str| {
            loose_casts::float(
                present(&book, name)
                    .and_then(|side| first(side))
                    .and_then(|order| present(order, "price"))
                    .unwrap_or(&Value::Null),
            )
        };
        let (bid, ask) = (side("bids"), side("asks"));
        let asset = product_id.split('-').next().unwrap_or_default().to_owned();
        if bid > 0.0 && ask > 0.0 {
            map.insert(asset, (bid + ask) / 2.0);
        } else if bid > 0.0 {
            map.insert(asset, bid);
        } else if ask > 0.0 {
            map.insert(asset, ask);
        }
    }

    Ok(map)
}

/// The first item of a list, or the `"0"` key of an object.
fn first(value: &Value) -> Option<&Value> {
    match value {
        Value::Array(items) => items.first(),
        Value::Object(fields) => fields.get("0"),
        _ => None,
    }
    .filter(|value| !value.is_null())
}

/// The asset's daily closes in the account's currency, through its USD pair (converted on each day)
/// when the direct pair has none.
async fn historical_prices(
    client: &CoinbaseClient,
    rates: &mut CurrencyApi,
    asset: &str,
    currency: &str,
    start: Date,
    end: Date,
) -> laravel::Result<IndexMap<String, f64>> {
    let direct = closes(client, &format!("{asset}-{currency}"), start, end).await?;
    if !direct.is_empty() || currency == USD {
        return Ok(direct);
    }
    let mut prices = IndexMap::new();
    for (day, usd_price) in closes(client, &format!("{asset}-{USD}"), start, end).await? {
        let price = rates.convert(USD, currency, usd_price, &day).await?;
        if price > 0.0 {
            prices.insert(day, price);
        }
    }

    Ok(prices)
}

/// A product's positive daily closes by day, from its candles in windows of 300 days. A window
/// Coinbase fails on ends the walk with what came before it.
async fn closes(
    client: &CoinbaseClient,
    product_id: &str,
    start: Date,
    end: Date,
) -> laravel::Result<IndexMap<String, f64>> {
    let mut candles = Vec::new();
    let mut window_start = start;
    while window_start <= end {
        let window_end = window_start.checked_add(CANDLE_WINDOW_DAYS.days())?.min(end);
        let from = start_of_day(window_start)?.as_second();
        // The last second of the window's last day.
        let to = start_of_day(window_end)?.as_second() + 86_399;
        match client.product_candles(product_id, from, to).await {
            Ok(response) => candles.extend(each(present(&response, "candles").unwrap_or(&NO_ITEMS))?),
            Err(error) if transport::is_rate_limit_not_waited_out(&error) => return Err(error.into()),
            Err(error) => {
                tracing::warn!(
                    product_id,
                    start = %window_start,
                    end = %window_end,
                    error = %error,
                    "Coinbase historical candles failed"
                );
                break;
            }
        }
        window_start = window_end.tomorrow()?;
    }

    let mut prices = IndexMap::new();
    for candle in candles {
        let close = loose_casts::float(present(&candle, "close").unwrap_or(&Value::Null));
        let Some(time) = present(&candle, "start") else {
            continue;
        };
        if close <= 0.0 {
            continue;
        }
        let day = date_of(Timestamp::from_second(loose_casts::int(time))?);
        prices.insert(day.to_string(), close);
    }

    Ok(prices)
}
