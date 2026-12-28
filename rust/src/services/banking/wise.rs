//! Wise: `App\Services\Banking\WiseClient`, the balance and transaction syncs of one currency
//! wallet (`WiseBalanceSyncService`, `WiseTransactionSyncService`), and the run over a connection's
//! wallets (`Sync\WiseSyncer`).
//!
//! A wallet's account is keyed `"{profileId}:{currency}"`: Wise holds one wallet per currency per
//! profile, personal and business alike.

use laravel::db;
use laravel::http::client::{self, PendingRequest, Response};
use laravel::model::create;
use laravel::time::{Timestamp, ToSpan};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use super::transaction_sync::day;
use super::{BankingError, TransientFailure};
use crate::enums::TransactionSource;
use crate::events::TransactionCreated;
use crate::models::{Account, AccountBalance, BankingConnection, Transaction};
use crate::rules::cast_to_int;
use crate::support::{dates, money, strings, loose_casts};

const BASE_URL: &str = "https://api.wise.com";

/// Wall-clock budget for a whole connection, inside the sync job's two-minute timeout: a long
/// history or a slow Wise stops the run short instead of getting the job killed. Per connection,
/// not per wallet, as Wise has one wallet per currency.
const SYNC_BUDGET_SECONDS: i64 = 90;

/// A client authenticated with a user's Wise API token.
pub struct WiseClient {
    api_token: String,
}

impl WiseClient {
    #[must_use]
    pub fn new(api_token: impl Into<String>) -> Self {
        Self {
            api_token: api_token.into(),
        }
    }

    /// The token's profiles, personal and business.
    ///
    /// # Errors
    ///
    /// See [`Self::get`].
    pub async fn profiles(&self) -> Result<Value, BankingError> {
        self.get("/v1/profiles", "get", &[]).await
    }

    /// A profile's multi-currency account: the first Wise lists, or nothing.
    ///
    /// # Errors
    ///
    /// See [`Self::get`]; and PHP's type error when the first account isn't an object.
    pub async fn borderless_account(&self, profile_id: i64) -> Result<Value, BankingError> {
        let accounts = self
            .get(
                "/v2/borderless-accounts",
                "get",
                &[("profileId", profile_id.to_string())],
            )
            .await?;
        let first = match &accounts {
            Value::Array(items) => items.first(),
            Value::Object(fields) => fields.get("0"),
            _ => None,
        };

        match first {
            None | Some(Value::Null) => Ok(json!([])),
            Some(account @ (Value::Array(_) | Value::Object(_))) => Ok(account.clone()),
            Some(other) => Err(return_type_error("getBorderlessAccount", other)),
        }
    }

    /// One page of a profile's monetary activities between `since` and `until`. Wise returns the
    /// next page's cursor as `cursor` but only reads it back as `nextCursor`.
    ///
    /// # Errors
    ///
    /// See [`Self::get`].
    pub async fn activities(
        &self,
        profile_id: i64,
        since: &str,
        until: &str,
        cursor: Option<&str>,
    ) -> Result<Value, BankingError> {
        let mut query = vec![
            ("size", "100".to_owned()),
            ("since", since.to_owned()),
            ("until", until.to_owned()),
        ];
        if let Some(cursor) = cursor {
            query.push(("nextCursor", cursor.to_owned()));
        }

        self.get(&format!("/v1/profiles/{profile_id}/activities"), "get", &query)
            .await
    }

    /// A GET whose answer must decode to a list or an object (an empty body is an empty list).
    /// An unattended sync can do nothing about Wise being down or slow, so a timeout or a 5xx is
    /// [`BankingError::Transient`]; the statuses the sync job acts on (401, 403, 429) and every
    /// other failure stay as they are.
    async fn get(&self, path: &str, method: &str, query: &[(&str, String)]) -> Result<Value, BankingError> {
        // Encoded as Guzzle does (RFC 3986: a space is `%20`, not `+`).
        let url = if query.is_empty() {
            path.to_owned()
        } else {
            let pairs: Vec<String> = query
                .iter()
                .map(|(name, value)| format!("{name}={}", strings::rawurlencode(value)))
                .collect();
            format!("{path}?{}", pairs.join("&"))
        };
        let request = self.client().get(url);

        let response = match request.await {
            Ok(response) if response.successful() => response,
            Ok(response) => {
                log_failure(&response);
                if response.status().as_u16() >= 500 {
                    return Err(transient(
                        "Wise could not serve the request right now.",
                        Some(&response),
                    ));
                }
                return Err(client::Error::Status(Box::new(response)).into());
            }
            Err(client::Error::Connection(_)) => return Err(transient("Wise did not respond in time.", None)),
            Err(error) => return Err(error.into()),
        };

        match response.json::<Value>() {
            Ok(Value::Null) | Err(_) => Ok(json!([])),
            Ok(body @ (Value::Array(_) | Value::Object(_))) => Ok(body),
            Ok(other) => Err(BankingError::Malformed(format!(
                "App\\Services\\Banking\\WiseClient::{method}(): Return value must be of type array, {} returned",
                value_type(&other)
            ))),
        }
    }

    fn client(&self) -> PendingRequest {
        // PHP also connects within 5 seconds; the client's connect timeout is app-wide (10).
        client::base_url(BASE_URL)
            .timeout(15.seconds())
            .token(&self.api_token)
            .accept_json()
    }
}

/// PHP's `throw` callback: a warning for a Wise outage, an error for anything else.
fn log_failure(response: &Response) {
    let status = response.status().as_u16();
    let body = response.json::<Value>().ok();
    if status >= 500 {
        tracing::warn!(status, ?body, "Wise API error");
    } else {
        tracing::error!(status, ?body, "Wise API error");
    }
}

/// `TransientBankingProviderException` as Wise's client raises it: no provider code, no operation.
fn transient(message: &str, response: Option<&Response>) -> BankingError {
    BankingError::Transient(TransientFailure {
        message: message.to_owned(),
        provider: Some("wise".to_owned()),
        status_code: response.map(|response| response.status().as_u16()),
        provider_code: None,
        operation: None,
        response: response.map(|response| Box::new(response.clone())),
    })
}

fn return_type_error(method: &str, value: &Value) -> BankingError {
    BankingError::Malformed(format!(
        "App\\Services\\Banking\\WiseClient::{method}(): Return value must be of type array, {} returned",
        value_type(value)
    ))
}

/// The type PHP names in a type error.
#[must_use]
pub fn value_type(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "bool",
        Value::Number(number) if number.is_f64() => "float",
        Value::Number(_) => "int",
        Value::String(_) => "string",
        Value::Array(_) | Value::Object(_) => "array",
    }
}

/// Syncs every wallet of a Wise connection, balance first, and returns the run's metadata for the
/// sync log. A wallet the budget leaves out waits for the next run.
///
/// # Errors
///
/// A wallet's transaction sync failing, or a balance failing other than transiently.
pub async fn sync(connection: &BankingConnection, is_first_sync: bool) -> laravel::Result<Value> {
    let today = laravel::now().date();
    let date_from = match connection.last_synced_at {
        _ if is_first_sync => dates::add_months_overflowing(today, -12),
        Some(synced_at) => dates::app_date(synced_at),
        None => dates::add_months_overflowing(today, -1),
    }
    .to_string();
    let date_to = today.to_string();
    let client = WiseClient::new(
        connection
            .api_token
            .as_ref()
            .map(|token| token.as_str().to_owned())
            .unwrap_or_default(),
    );
    let deadline = laravel::now().timestamp().checked_add(SYNC_BUDGET_SECONDS.seconds())?;

    let accounts = connection.accounts().order_by(Account::id).get().await?;
    let mut per_account = Map::new();
    let (mut balances_failed, mut wallets_skipped) = (0, 0);

    for account in &accounts {
        if laravel::now().timestamp() >= deadline {
            wallets_skipped += 1;
            continue;
        }

        // Balance first, and its failure must not cost the transactions.
        match sync_balance(account, &client).await {
            Ok(()) => {}
            Err(error)
                if error
                    .downcast_ref::<BankingError>()
                    .is_some_and(BankingError::is_transient) =>
            {
                balances_failed += 1;
                tracing::warn!(account_id = %account.id, error = %error, "Wise balance sync failed, continuing");
            }
            Err(error) => return Err(error),
        }

        let created = sync_transactions(account, &client, &date_from, &date_to, Some(deadline)).await?;
        // Keyed by name, as PHP's array: a later wallet of the same name replaces the count of an
        // earlier one, in its place, and the total sums what is left.
        per_account.insert(account.name.clone(), json!(created));
    }
    let synced: u64 = per_account.values().filter_map(Value::as_u64).sum();

    Ok(json!({
        "transactions_synced": synced,
        "transactions_per_account": loose_casts::as_decoded_array(&Value::Object(per_account)),
        "balances_failed": balances_failed,
        "wallets_skipped_on_budget": wallets_skipped,
    }))
}

/// The wallet a `"{profileId}:{currency}"` key names, or PHP's warning when it has no colon.
fn wallet(account: &Account) -> laravel::Result<Option<(i64, String)>> {
    let Some(key) = account
        .external_account_id
        .as_deref()
        .filter(|key| !key.is_empty() && *key != "0")
    else {
        return Ok(None);
    };
    let Some((profile, currency)) = key.split_once(':') else {
        return Err(laravel::Error::msg("Undefined array key 1"));
    };

    Ok(Some((cast_to_int(profile), currency.to_owned())))
}

/// Stores today's balance of a wallet as its borderless account reports it
/// (`WiseBalanceSyncService::sync`).
///
/// # Errors
///
/// The provider failing, or a wallet id without a currency.
pub async fn sync_balance(account: &Account, client: &WiseClient) -> laravel::Result<()> {
    let Some((profile_id, currency)) = wallet(account)? else {
        return Ok(());
    };
    let borderless = client.borderless_account(profile_id).await?;

    let balances = match &borderless["balances"] {
        Value::Array(items) => items.clone(),
        Value::Object(fields) => fields.values().cloned().collect(),
        Value::Null => Vec::new(),
        scalar => vec![scalar.clone()],
    };
    let Some(wallet_balance) = balances
        .iter()
        .find(|balance| loosely_equals(&balance["currency"], &currency))
    else {
        return Ok(());
    };
    let value = &wallet_balance["amount"]["value"];
    if value.is_null() {
        return Ok(());
    }

    let amount = money::to_minor(loose_casts::float(value), &account.currency_code);
    let today = laravel::now().date();
    AccountBalance::update_or_create(
        AccountBalance::account_id.eq(account.id) & AccountBalance::balance_date.eq(today),
        create!(AccountBalance {
            account_id: account.id,
            balance_date: today,
            balance: amount,
            ..
        }),
    )
    .await?;
    tracing::info!(account_id = %account.id, currency, balance = amount, "Synced Wise balance");

    Ok(())
}

/// `data_get($item, 'currency') == $currency` for a currency code.
fn loosely_equals(value: &Value, currency: &str) -> bool {
    match value {
        Value::String(text) => text == currency,
        Value::Null | Value::Array(_) | Value::Object(_) => false,
        scalar => loose_casts::string(scalar).is_some_and(|text| text == currency),
    }
}

/// Imports a wallet's activities between `date_from` and `date_to`, page by page until Wise has no
/// more or the deadline passes, and returns how many transactions it created
/// (`WiseTransactionSyncService::sync`).
///
/// # Errors
///
/// The provider failing, or a payload PHP's types refuse.
pub async fn sync_transactions(
    account: &Account,
    client: &WiseClient,
    date_from: &str,
    date_to: &str,
    deadline: Option<Timestamp>,
) -> laravel::Result<usize> {
    let Some((profile_id, currency)) = wallet(account)? else {
        return Ok(0);
    };
    let since = format!("{date_from}T00:00:00Z");
    let until = format!("{date_to}T23:59:59Z");
    let mut cursor = Value::Null;
    let mut created = 0;

    loop {
        let result = client
            .activities(profile_id, &since, &until, cursor_argument(&cursor)?.as_deref())
            .await?;
        let activities = match &result["activities"] {
            Value::Null => Vec::new(),
            Value::Array(items) => items.clone(),
            Value::Object(fields) => fields.values().cloned().collect(),
            other => {
                return Err(BankingError::Malformed(format!(
                    "App\\Services\\Banking\\WiseTransactionSyncService::importPage(): Argument #2 ($activities) must be of type array, {} given",
                    value_type(other)
                ))
                .into());
            }
        };
        cursor = result["cursor"].clone();

        for activity in &activities {
            if import(account, activity, &currency).await? {
                created += 1;
            }
        }

        let has_more_pages = !cursor.is_null() && !activities.is_empty();
        let ran_out_of_budget =
            has_more_pages && deadline.is_some_and(|deadline| laravel::now().timestamp() >= deadline);
        if ran_out_of_budget {
            tracing::warn!(account_id = %account.id, currency, new_transactions = created, "Wise transaction walk stopped on its time budget");
        }
        if !has_more_pages || ran_out_of_budget {
            break;
        }
    }
    tracing::info!(account_id = %account.id, currency, new_transactions = created, date_from, date_to, "Synced Wise transactions");

    Ok(created)
}

/// The cursor as `getActivities(?string $cursor)` takes it: a scalar coerced to a string, an array
/// refused.
fn cursor_argument(cursor: &Value) -> laravel::Result<Option<String>> {
    match cursor {
        Value::Null => Ok(None),
        Value::Array(_) | Value::Object(_) => Err(BankingError::Malformed(
            "App\\Services\\Banking\\WiseClient::getActivities(): Argument #4 ($cursor) must be of type ?string, array given"
                .to_owned(),
        )
        .into()),
        scalar => Ok(loose_casts::string(scalar)),
    }
}

/// One activity as a wallet transaction: its amount in the wallet's currency, signed.
struct Parsed {
    amount: i64,
    description: String,
}

/// Imports one activity unless it is a card check, doesn't touch the wallet, or is already there
/// (by fingerprint or Wise's id, trashed rows included).
async fn import(account: &Account, activity: &Value, currency: &str) -> laravel::Result<bool> {
    if activity["type"].as_str() == Some("CARD_CHECK") {
        return Ok(false);
    }
    if !activity.is_object() && !activity.is_array() {
        return Err(BankingError::Malformed(format!(
            "App\\Services\\Banking\\WiseTransactionSyncService::parseActivity(): Argument #1 ($activity) must be of type array, {} given",
            value_type(activity)
        ))
        .into());
    }
    let Some(parsed) = parse(activity, currency) else {
        return Ok(false);
    };

    let external_id = match &activity["id"] {
        Value::Null => None,
        id => Some(loose_casts::string(id).ok_or_else(|| laravel::Error::msg("Array to string conversion"))?),
    };
    let created_on = loose_casts::string(&activity["createdOn"]).unwrap_or_default();
    let fingerprint = fingerprint(external_id.as_deref(), &created_on, &parsed, currency);

    let mut same = Transaction::dedup_fingerprint.eq(&fingerprint);
    if let Some(id) = &external_id {
        same |= Transaction::external_transaction_id.eq(id);
    }
    // Trashed rows included: a transaction the user deleted is not imported again.
    let known = Transaction::query()
        .filter(Transaction::account_id.eq(account.id) & same)
        .exists()
        .await?;
    if known {
        return Ok(false);
    }

    let transaction_date = if activity["createdOn"].is_null() {
        laravel::now().date().to_string()
    } else {
        created_on.chars().take(10).collect()
    };
    let created = create!(Transaction {
        user_id: account.user_id,
        space_id: account.space_id,
        account_id: account.id,
        description: parsed.description.clone(),
        original_description: Some(parsed.description),
        transaction_date: day(&transaction_date)?,
        amount: parsed.amount,
        currency_code: currency.to_owned(),
        source: TransactionSource::Wise,
        external_transaction_id: external_id,
        dedup_fingerprint: Some(fingerprint),
        raw_data: Some(loose_casts::as_decoded_array(activity)),
    })
    .await;
    let transaction = match created {
        Ok(transaction) => transaction,
        Err(error) if db::is_unique_violation(&error) => return Ok(false),
        Err(error) => return Err(error),
    };
    TransactionCreated { transaction }.dispatch().await?;

    Ok(true)
}

/// The activity's amount in the wallet's currency, or `None` when it doesn't touch the wallet:
/// the primary amount when it is in that currency, else the secondary one (a foreign-currency
/// spend shows the wallet's equivalent there). Card payments are debits; anything else is a credit
/// only when Wise wraps its amount in `<positive>`.
fn parse(activity: &Value, wallet_currency: &str) -> Option<Parsed> {
    let primary = loose_casts::string(&activity["primaryAmount"]).unwrap_or_default();
    let secondary = loose_casts::string(&activity["secondaryAmount"]).unwrap_or_default();
    let is_positive = primary.contains("<positive>");

    let value = [&primary, &secondary].into_iter().find_map(|amount| {
        amount_and_currency(strings::trim(&strings::strip_tags(amount)))
            .filter(|(_, currency)| currency == wallet_currency)
            .map(|(value, _)| value)
    })?;

    let kind = activity["type"].as_str().unwrap_or_default();
    let sign = if matches!(kind, "CARD_PAYMENT" | "CARD_CASHBACK_REVERSAL") || !is_positive {
        -1
    } else {
        1
    };

    Some(Parsed {
        amount: money::to_minor(value, wallet_currency) * sign,
        description: strings::trim(&strings::strip_tags(
            &loose_casts::string(&activity["title"]).unwrap_or_default(),
        ))
        .to_owned(),
    })
}

/// `"1,234.56 EUR"` or `"+ 500 EUR"` as `(1234.56, "EUR")`: signs and thousands separators
/// dropped, then a number and a three-letter code.
fn amount_and_currency(text: &str) -> Option<(f64, String)> {
    let cleaned: String = text.chars().filter(|c| !matches!(c, '+' | '-' | ',')).collect();
    let cleaned = strings::trim(&cleaned);
    let (number, currency) = cleaned.split_once([' ', '\t', '\n', '\r', '\x0b', '\x0c'])?;
    let currency = currency.trim_start_matches([' ', '\t', '\n', '\r', '\x0b', '\x0c']);
    let is_number = !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit() || b == b'.');
    let is_code = currency.len() == 3 && currency.bytes().all(|b| b.is_ascii_uppercase());

    (is_number && is_code).then(|| (crate::rules::cast_to_float(number), currency.to_owned()))
}

/// `fp_` and the SHA-256 of Wise's activity id, or, for an activity without one, of its day, amount,
/// currency and description.
fn fingerprint(external_id: Option<&str>, created_on: &str, parsed: &Parsed, currency: &str) -> String {
    let source = match external_id {
        Some(id) => format!("wise_activity_id\x1f{id}"),
        None => format!(
            "{}\x1f{}\x1f{currency}\x1f{}",
            created_on.chars().take(10).collect::<String>(),
            parsed.amount,
            parsed.description
        ),
    };

    format!("fp_{}", hex::encode(Sha256::digest(source.as_bytes())))
}
