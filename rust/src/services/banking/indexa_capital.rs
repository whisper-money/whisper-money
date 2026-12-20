//! Indexa Capital: `App\Services\Banking\IndexaCapitalClient`, the daily portfolio values of one
//! account (`IndexaCapitalBalanceSyncService`), and the run over a connection's accounts
//! (`Sync\IndexaCapitalSyncer`). Indexa holds investments only: a sync records balances, never
//! transactions.

use laravel::http::client::{PendingRequest, Response};
use laravel::model::create;
use laravel::time::civil::Date;
use serde_json::{Value, json};

use super::wise::php_type;
use super::{BankingError, transport};
use crate::enums::BankingProvider;
use crate::models::{Account, AccountBalance, BankingConnection, User};
use crate::services::currency_api::CurrencyApi;
use crate::support::{money, php_value};

const BASE_URL: &str = "https://api.indexacapital.com";
const PROVIDER: BankingProvider = BankingProvider::IndexaCapital;

/// A client authenticated with a user's Indexa Capital API token.
pub struct IndexaCapitalClient {
    api_token: String,
}

impl IndexaCapitalClient {
    #[must_use]
    pub fn new(api_token: impl Into<String>) -> Self {
        Self {
            api_token: api_token.into(),
        }
    }

    /// The token's user, with the list of its accounts: `getUser()`.
    ///
    /// # Errors
    ///
    /// See [`Self::get`].
    pub async fn user(&self) -> Result<Value, BankingError> {
        self.get("/users/me").await
    }

    /// An account's performance, its daily portfolio values included: `getPerformance()`. Indexa
    /// answers 404 for an account with no data yet, which is no performance rather than an error.
    ///
    /// # Errors
    ///
    /// Any other failed response, translated as the other requests are, but not logged.
    pub async fn performance(&self, account_number: &str) -> Result<Value, BankingError> {
        let response = match self
            .client()
            .get(format!("/accounts/{account_number}/performance"))
            .await
        {
            Ok(response) => response,
            Err(error) => return Err(transport::translated(PROVIDER, error)),
        };
        if response.status().as_u16() == 404 {
            tracing::info!(account_number, "No Indexa Capital performance data available");

            return Ok(json!([]));
        }
        if !response.successful() {
            return Err(transport::failed(PROVIDER, response));
        }

        Ok(match response.json::<Value>() {
            Ok(body @ (Value::Array(_) | Value::Object(_))) => body,
            _ => json!([]),
        })
    }

    /// A GET whose answer must decode to a list or an object (an empty body is an empty list).
    ///
    /// # Errors
    ///
    /// The failure translated by [`transport::send`]; PHP's return type error for a scalar body.
    async fn get(&self, path: &str) -> Result<Value, BankingError> {
        let response = transport::send(PROVIDER, self.client().get(path), Some(log_failure)).await?;

        match response.json::<Value>() {
            Ok(Value::Null) | Err(_) => Ok(json!([])),
            Ok(body @ (Value::Array(_) | Value::Object(_))) => Ok(body),
            Ok(other) => Err(BankingError::Malformed(format!(
                "App\\Services\\Banking\\IndexaCapitalClient::get(): Return value must be of type array, {} returned",
                php_type(&other)
            ))),
        }
    }

    fn client(&self) -> PendingRequest {
        transport::client(BASE_URL)
            .header("X-AUTH-TOKEN", &self.api_token)
            .accept_json()
    }
}

fn log_failure(response: &Response) {
    transport::log_failure("Indexa Capital", response);
}

/// Syncs the balances of every account of an Indexa Capital connection. Its sync log carries no
/// metadata.
///
/// # Errors
///
/// An account's sync failing.
pub async fn sync(connection: &BankingConnection, is_first_sync: bool) -> laravel::Result<Value> {
    let client = IndexaCapitalClient::new(
        connection
            .api_token
            .as_ref()
            .map(|token| token.as_str().to_owned())
            .unwrap_or_default(),
    );
    let mut rates = CurrencyApi::default();
    let accounts = connection.accounts().order_by(Account::id).get().await?;
    for account in &accounts {
        sync_balances(account, &client, is_first_sync, &mut rates).await?;
    }

    Ok(json!([]))
}

/// Stores an account's daily portfolio values: every day Indexa offers on a first sync, and from
/// the last recorded balance on (that day included, as it may have been incomplete) after it.
/// Each day also records the amount invested, in the user's currency.
///
/// # Errors
///
/// The provider failing, or a payload PHP's types refuse.
pub async fn sync_balances(
    account: &Account,
    client: &IndexaCapitalClient,
    is_first_sync: bool,
    rates: &mut CurrencyApi,
) -> laravel::Result<()> {
    // PHP's `! $account->external_account_id`: "0" is as good as none.
    let Some(external_id) = account
        .external_account_id
        .as_deref()
        .filter(|id| !id.is_empty() && *id != "0")
    else {
        return Ok(());
    };
    let performance = client.performance(external_id).await?;
    let portfolios = &performance["portfolios"];
    let net_amounts = &performance["net_amounts"];
    if !php_value::bool(portfolios) {
        tracing::warn!(account_id = %account.id, external_id, "No portfolio data from Indexa Capital");

        return Ok(());
    }
    let entries: Vec<&Value> = match portfolios {
        Value::Array(items) => items.iter().collect(),
        Value::Object(fields) => fields.values().collect(),
        other => {
            return Err(laravel::Error::msg(format!(
                "foreach() argument must be of type array|object, {} given",
                php_type(other)
            )));
        }
    };

    let since = last_synced_date(account, is_first_sync).await?;
    let account_currency = account.currency_code.to_uppercase();
    let user_currency = User::query()
        .filter(User::id.eq(account.user_id))
        .first()
        .await?
        .map(|user| user.currency_code.to_uppercase())
        .unwrap_or_default();
    let mut count = 0;

    for entry in entries {
        let (Some(date), Some(value)) = (present_text(&entry["date"]), present(&entry["total_amount"])) else {
            continue;
        };
        if since.as_deref().is_some_and(|since| date.as_str() < since) {
            continue;
        }

        let balance = money::to_minor(php_value::float(value), &account_currency);
        let invested = invested_amount(entry, net_amounts, &date, &account_currency, &user_currency, rates).await?;
        write_balance(account, &date, balance, invested).await?;
        count += 1;
    }
    tracing::info!(account_id = %account.id, days_synced = count, since_date = ?since, "Synced Indexa Capital balances");

    Ok(())
}

/// `BalanceSyncResumePoint::lastSyncedDate()`: the last balance date already recorded, or none on
/// a first sync or with no balances yet.
pub(super) async fn last_synced_date(account: &Account, is_first_sync: bool) -> laravel::Result<Option<String>> {
    if is_first_sync {
        return Ok(None);
    }
    let latest = AccountBalance::query()
        .filter(AccountBalance::account_id.eq(account.id))
        .order_by(AccountBalance::balance_date.desc())
        .first()
        .await?;

    Ok(latest.map(|balance| balance.balance_date.to_string()))
}

/// The amount invested on the day: the cumulative net inflow Indexa keys by `YYYYMMDD`, or the
/// portfolio value less its return without one, converted to the user's currency.
async fn invested_amount(
    entry: &Value,
    net_amounts: &Value,
    date: &str,
    account_currency: &str,
    user_currency: &str,
    rates: &mut CurrencyApi,
) -> laravel::Result<Option<i64>> {
    let mut amount = None;
    if php_value::bool(net_amounts)
        && let Value::Object(fields) = net_amounts
        && let Some(net) = fields.get(&date.replace('-', "")).and_then(present)
    {
        amount = Some(php_value::float(net));
    }
    if amount.is_none()
        && let (Some(total), Some(gain)) = (present(&entry["total_amount"]), present(&entry["return"]))
    {
        amount = Some(php_value::float(total) - php_value::float(gain));
    }
    let Some(mut amount) = amount else {
        return Ok(None);
    };
    if !account_currency.eq_ignore_ascii_case(user_currency) {
        amount = rates.convert(account_currency, user_currency, amount, date).await?;
    }

    Ok(Some(money::to_minor(amount, user_currency)))
}

/// `updateOrCreate` of the day's balance, the invested amount only when there is one.
pub(super) async fn write_balance(
    account: &Account,
    date: &str,
    balance: i64,
    invested: Option<i64>,
) -> laravel::Result<()> {
    let day: Date = date.parse()?;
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

/// `$entry[...] ?? null`: the value, unless it is missing or null.
fn present(value: &Value) -> Option<&Value> {
    (!value.is_null()).then_some(value)
}

/// A present value as the text PHP compares and stores it as a date.
fn present_text(value: &Value) -> Option<String> {
    present(value).and_then(php_value::string)
}
