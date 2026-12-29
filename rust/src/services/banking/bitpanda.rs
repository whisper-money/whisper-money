//! Bitpanda: its client, the portfolio value of one account, and the run over a connection's
//! accounts. A Bitpanda account is one aggregated portfolio: a sync records today's value, priced
//! with Bitpanda's own ticker, and the amount invested from the fiat deposits and withdrawals.

use laravel::http::client::{PendingRequest, Response};
use laravel::model::create;
use laravel::time::civil::Date;
use serde_json::{Value, json};

use super::wise::value_type;
use super::{BankingError, Synced, transport};
use crate::enums::BankingProvider;
use crate::models::{Account, AccountBalance, BankingConnection, User};
use crate::services::currency_api::CurrencyApi;
use crate::support::{loose_casts, money, sleep, strings};

const BASE_URL: &str = "https://api.bitpanda.com/v1";
const PROVIDER: BankingProvider = BankingProvider::Bitpanda;

/// The pauses before each retry of a rate-limited request: `RETRY_BACKOFF_MS`.
const RETRY_BACKOFF_SECONDS: [i64; 3] = [10, 30, 60];

const USD: &str = "USD";

/// A client authenticated with a user's Bitpanda API key.
pub struct BitpandaClient {
    api_key: String,
}

impl BitpandaClient {
    #[must_use]
    pub fn new(api_key: impl Into<String>) -> Self {
        Self {
            api_key: api_key.into(),
        }
    }

    /// The crypto wallets with their balances.
    ///
    /// # Errors
    ///
    /// See [`Self::get`].
    pub async fn crypto_wallets(&self) -> Result<Value, BankingError> {
        self.get("/wallets", &[]).await
    }

    /// The fiat wallets with their balances.
    ///
    /// # Errors
    ///
    /// See [`Self::get`].
    pub async fn fiat_wallets(&self) -> Result<Value, BankingError> {
        self.get("/fiatwallets", &[]).await
    }

    /// Bitpanda's prices of every asset in each fiat it quotes.
    ///
    /// # Errors
    ///
    /// See [`Self::get`].
    pub async fn ticker_prices(&self) -> Result<Value, BankingError> {
        self.get("/ticker", &[]).await
    }

    /// Every fiat transaction of a type, oldest first, walking the cursor pages Bitpanda lists
    /// newest first.
    ///
    /// # Errors
    ///
    /// See [`Self::get`]; or a page of an unexpected shape.
    pub async fn all_fiat_transactions(&self, kind: &str) -> laravel::Result<Vec<Value>> {
        let mut transactions = Vec::new();
        let mut cursor: Option<String> = None;

        loop {
            let mut query = vec![("page_size", "100".to_owned()), ("type", kind.to_owned())];
            if let Some(cursor) = cursor.as_ref().filter(|cursor| loose_casts::bool(&json!(cursor))) {
                query.push(("cursor", cursor.clone()));
            }
            let page = self.get("/fiatwallets/transactions", &query).await?;
            let Value::Object(fields) = &page else {
                return Err(laravel::Error::msg("Undefined array key \"data\""));
            };
            let data = fields
                .get("data")
                .ok_or_else(|| laravel::Error::msg("Undefined array key \"data\""))?;
            if !loose_casts::bool(data) {
                break;
            }
            match data {
                Value::Array(items) => transactions.extend(items.iter().cloned()),
                Value::Object(items) => transactions.extend(items.values().cloned()),
                other => {
                    return Err(laravel::Error::msg(format!(
                        "foreach() argument must be of type array|object, {} given",
                        value_type(other)
                    )));
                }
            }

            let next = match fields.get("meta") {
                Some(Value::Object(meta)) => meta.get("next_cursor").cloned().unwrap_or(Value::Null),
                _ => Value::Null,
            };
            if !loose_casts::bool(&next) {
                break;
            }
            cursor = loose_casts::string(&next);
        }
        transactions.reverse();

        Ok(transactions)
    }

    /// An authenticated GET, retried after 10, 30 and 60 seconds while Bitpanda answers 429. The
    /// transport failures are translated outside the retry, so a rate limit is still one to it.
    ///
    /// # Errors
    ///
    /// The last failure, translated by [`transport::send`]; [`BankingError::Malformed`] for an
    /// answer that doesn't decode to a list or an object.
    async fn get(&self, path: &str, query: &[(&str, String)]) -> Result<Value, BankingError> {
        let url = if query.is_empty() {
            path.to_owned()
        } else {
            let pairs: Vec<String> = query
                .iter()
                .map(|(key, value)| format!("{key}={}", strings::rawurlencode(value)))
                .collect();
            format!("{path}?{}", pairs.join("&"))
        };
        let mut pauses = RETRY_BACKOFF_SECONDS.iter();
        let response = loop {
            match transport::send(PROVIDER, self.client().get(&url), Some(log_failure)).await {
                Err(error) if is_rate_limited(&error) => match pauses.next() {
                    Some(seconds) => sleep::seconds(*seconds).await,
                    None => return Err(error),
                },
                sent => break sent?,
            }
        };

        match response.json::<Value>() {
            Ok(body @ (Value::Array(_) | Value::Object(_))) => Ok(body),
            Ok(other) => Err(return_type_error(value_type(&other))),
            Err(_) => Err(return_type_error("null")),
        }
    }

    fn client(&self) -> PendingRequest {
        transport::client(BASE_URL)
            .header("X-Api-Key", &self.api_key)
            .accept_json()
    }
}

/// Whether the failure is a 429, the only one waited out.
fn is_rate_limited(error: &BankingError) -> bool {
    matches!(error, BankingError::Http(_))
        && error
            .response()
            .is_some_and(|response| response.status().as_u16() == 429)
}

fn return_type_error(returned: &str) -> BankingError {
    BankingError::Malformed(format!(
        "App\\Services\\Banking\\BitpandaClient::get(): Return value must be of type array, {returned} returned"
    ))
}

fn log_failure(response: &Response) {
    transport::log_failure("Bitpanda", response);
}

/// Syncs the portfolio of every account of a Bitpanda connection. Its sync log carries no metadata.
///
/// # Errors
///
/// An account's sync failing.
pub async fn sync(connection: &BankingConnection, _is_first_sync: bool) -> laravel::Result<Synced> {
    let client = BitpandaClient::new(
        connection
            .api_token
            .as_ref()
            .map(|token| token.as_str().to_owned())
            .unwrap_or_default(),
    );
    let mut rates = CurrencyApi::default();
    let accounts = connection.accounts().order_by(Account::id).get().await?;
    let mut balances_given = Vec::new();
    for account in &accounts {
        if sync_account(account, &client, &mut rates).await? {
            balances_given.push(account.id);
        }
    }

    Ok(Synced::balances(balances_given))
}

/// Records today's portfolio value of an account, with the net amount invested in the user's
/// currency when Bitpanda lists any deposit or withdrawal, and returns whether it did: an account
/// without an external id is left alone.
///
/// # Errors
///
/// The provider failing, or a payload of an unexpected shape.
pub async fn sync_account(
    account: &Account,
    client: &BitpandaClient,
    rates: &mut CurrencyApi,
) -> laravel::Result<bool> {
    if !loose_casts::bool(&json!(account.external_account_id)) {
        return Ok(false);
    }
    let user_currency = User::query()
        .filter(User::id.eq(account.user_id))
        .first()
        .await?
        .map(|user| user.currency_code.to_uppercase())
        .unwrap_or_default();
    let invested = invested_amount(client, &user_currency, rates).await?;

    let target = account.currency_code.to_uppercase();
    let ticker = client.ticker_prices().await?;
    let mut total = 0.0;
    total += crypto_value(client, &ticker, &target, rates).await?;
    total += fiat_value(client, &target, rates).await?;

    write_balance(account, money::to_minor(total, &target), invested).await?;

    Ok(true)
}

/// The crypto wallets priced with Bitpanda's ticker. A wallet empty, unnamed or deleted counts
/// nothing, and so does one whose asset has no price.
async fn crypto_value(
    client: &BitpandaClient,
    ticker: &Value,
    target: &str,
    rates: &mut CurrencyApi,
) -> laravel::Result<f64> {
    let wallets = client.crypto_wallets().await?;
    let mut total = 0.0;

    for wallet in listed(&wallets)? {
        let attributes = &wallet["attributes"];
        let balance = loose_casts::float(field(attributes, "balance")?);
        let symbol = field(attributes, "cryptocoin_symbol")?;
        let deleted = field(attributes, "deleted")?;
        if balance <= 0.0 || !loose_casts::bool(symbol) || loose_casts::bool(deleted) {
            continue;
        }
        let symbol = loose_casts::string(symbol).unwrap_or_default();
        let Some(price) = ticker_price(ticker, &symbol, target, rates).await? else {
            tracing::warn!(asset = %symbol, target_currency = target, "Bitpanda ticker price not found for asset");
            continue;
        };
        total += balance * price;
    }

    Ok(total)
}

/// The fiat wallets, converted to the account's currency when they hold another.
async fn fiat_value(client: &BitpandaClient, target: &str, rates: &mut CurrencyApi) -> laravel::Result<f64> {
    let wallets = client.fiat_wallets().await?;
    let today = laravel::now().date().to_string();
    let mut total = 0.0;

    for wallet in listed(&wallets)? {
        let attributes = &wallet["attributes"];
        let balance = loose_casts::float(field(attributes, "balance")?);
        let symbol = loose_casts::string(field(attributes, "fiat_symbol")?)
            .unwrap_or_default()
            .to_uppercase();
        if balance <= 0.0 || !loose_casts::bool(&json!(symbol)) {
            continue;
        }
        if symbol == target {
            total += balance;
        } else {
            total += rates.convert(&symbol, target, balance, &today).await?;
        }
    }

    Ok(total)
}

/// An asset's price in the target currency. Bitpanda only quotes a few fiats, so one it doesn't
/// quote is reached through the dollar price rather than leaving the holding unpriced.
async fn ticker_price(
    ticker: &Value,
    symbol: &str,
    target: &str,
    rates: &mut CurrencyApi,
) -> laravel::Result<Option<f64>> {
    let quoted = |currency: &str| match ticker.get(symbol) {
        Some(Value::Object(prices)) => prices.get(currency).filter(|price| !price.is_null()).cloned(),
        _ => None,
    };
    if let Some(price) = quoted(target) {
        return Ok(Some(loose_casts::float(&price)));
    }
    if target == USD {
        return Ok(None);
    }
    let Some(usd_price) = quoted(USD) else {
        return Ok(None);
    };
    let today = laravel::now().date().to_string();
    let converted = rates
        .convert(USD, target, loose_casts::float(&usd_price), &today)
        .await?;

    Ok((converted > 0.0).then_some(converted))
}

/// The net amount invested: finished deposits less finished withdrawals, in the user's currency,
/// or none when Bitpanda lists neither.
async fn invested_amount(
    client: &BitpandaClient,
    target: &str,
    rates: &mut CurrencyApi,
) -> laravel::Result<Option<i64>> {
    let deposits = client.all_fiat_transactions("deposit").await?;
    let withdrawals = client.all_fiat_transactions("withdrawal").await?;
    let deposited = fiat_transactions_total(&deposits, target, rates).await?;
    let withdrawn = fiat_transactions_total(&withdrawals, target, rates).await?;
    if deposited == 0.0 && withdrawn == 0.0 {
        return Ok(None);
    }

    Ok(Some(money::to_minor(deposited - withdrawn, target)))
}

/// The finished transactions' amounts, each converted from its fiat to the target currency.
async fn fiat_transactions_total(
    transactions: &[Value],
    target: &str,
    rates: &mut CurrencyApi,
) -> laravel::Result<f64> {
    let today = laravel::now().date().to_string();
    let mut total = 0.0;

    for transaction in transactions {
        let attributes = &transaction["attributes"];
        let status = &attributes["status"];
        let amount = loose_casts::float(&attributes["amount"]);
        if status != "finished" || amount <= 0.0 {
            continue;
        }
        let fiat = loose_casts::string(&attributes["fiat_id"])
            .unwrap_or_default()
            .to_uppercase();
        if fiat == target {
            total += amount;
        } else {
            total += rates.convert(&fiat, target, amount, &today).await?;
        }
    }

    Ok(total)
}

/// The items of a wallets answer's `data`: a list's, or an object's values.
fn listed(answer: &Value) -> laravel::Result<Vec<&Value>> {
    let Value::Object(fields) = answer else {
        return Err(laravel::Error::msg("Undefined array key \"data\""));
    };
    match fields.get("data") {
        None => Err(laravel::Error::msg("Undefined array key \"data\"")),
        Some(Value::Array(items)) => Ok(items.iter().collect()),
        Some(Value::Object(items)) => Ok(items.values().collect()),
        Some(other) => Err(laravel::Error::msg(format!(
            "foreach() argument must be of type array|object, {} given",
            value_type(other)
        ))),
    }
}

/// A field that must be there: an error when it is missing.
fn field<'a>(attributes: &'a Value, key: &str) -> laravel::Result<&'a Value> {
    attributes
        .get(key)
        .ok_or_else(|| laravel::Error::msg(format!("Undefined array key \"{key}\"")))
}

/// Creates or updates today's balance, with the invested amount only when there is one.
pub(super) async fn write_balance(account: &Account, balance: i64, invested: Option<i64>) -> laravel::Result<()> {
    write_balance_on(account, laravel::now().date(), balance, invested).await
}

/// Creates or updates the day's balance, with the invested amount only when there is one.
pub(super) async fn write_balance_on(
    account: &Account,
    day: Date,
    balance: i64,
    invested: Option<i64>,
) -> laravel::Result<()> {
    let existing = AccountBalance::query()
        .filter(AccountBalance::account_id.eq(account.id) & AccountBalance::balance_date.eq(day))
        .first()
        .await?;
    match existing {
        Some(mut existing) => {
            let mut changes = existing.update().balance(balance);
            if let Some(invested) = invested {
                changes = changes.invested_amount(Some(invested));
            }
            changes.await?;
        }
        None => {
            create!(AccountBalance {
                account_id: account.id,
                balance_date: day,
                balance: balance,
                invested_amount: invested,
                ..
            })
            .await?;
        }
    }

    Ok(())
}
