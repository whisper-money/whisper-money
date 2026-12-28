//! `OpenBankingConnectController`: connecting an API-key provider. The credentials are checked
//! against the provider, and the connection waits for its accounts to be mapped; during the
//! onboarding they are created and synced straight away.

use std::collections::HashMap;
use std::sync::LazyLock;

use laravel::model::create;
use laravel::prelude::*;
use regex::Regex;
use serde_json::{Map, Value, json};

use crate::actions::open_banking::{
    blocks_open_banking, create_accounts_from_pending, public_bank_named, subscribe_json,
};
use crate::enums::{BankingConnectionStatus, BankingProvider, BankingSyncTrigger, CredentialRule};
use crate::jobs::banking::SyncBankingConnectionJob;
use crate::locale::translate;
use crate::models::{BankingConnection, User};
use crate::rules::{RawInput, filled};
use crate::services::banking::BankingError;
use crate::support::loose_casts;

static COINBASE_KEY_NAME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)^(organizations/[a-z0-9-]+/apiKeys/[a-z0-9-]+|[a-f0-9]{8}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{12})$",
    )
    .expect("a valid pattern")
});

/// A provider's credential inputs checked against `BankingProvider::credentialRules()`
/// (`required|string` and the field's own rule) with Laravel's default messages, keyed by input.
///
/// # Errors
///
/// A `422` naming every failed rule.
pub fn validated_credentials(
    provider: BankingProvider,
    input: &Map<String, Value>,
) -> laravel::Result<HashMap<&'static str, String>> {
    let mut checks = RawInput::default();
    let mut credentials = HashMap::new();
    check_credentials(provider, input, &[], &mut checks, &mut credentials);

    Ok(checks.validated(Some(credentials))?)
}

/// A crypto exchange's credentials, as [`validated_credentials`] checks them, and the country the
/// user connects from (`required|string|size:2`), under `country`.
///
/// # Errors
///
/// A `422` naming every failed rule.
pub fn validated_exchange_credentials(
    provider: BankingProvider,
    input: &Map<String, Value>,
) -> laravel::Result<HashMap<&'static str, String>> {
    validated_exchange_credentials_with(provider, input, &[])
}

/// [`validated_exchange_credentials`] with the request's own `messages()`, keyed `field.rule`
/// (`regex`, `min`).
///
/// # Errors
///
/// A `422` naming every failed rule.
pub fn validated_exchange_credentials_with(
    provider: BankingProvider,
    input: &Map<String, Value>,
    messages: &[(&str, &str)],
) -> laravel::Result<HashMap<&'static str, String>> {
    let mut checks = RawInput::default();
    let mut credentials = HashMap::new();
    check_credentials(provider, input, messages, &mut checks, &mut credentials);

    match input.get("country").filter(|value| filled(Some(value))) {
        None => checks.reject("country", "The country field is required."),
        Some(value) => {
            if value.as_str().is_none() {
                checks.reject("country", "The country field must be a string.");
            }
            if laravel_size(value) != 2 {
                checks.reject("country", "The country field must be 2 characters.");
            }
            if let Some(country) = value.as_str() {
                credentials.insert("country", country.to_owned());
            }
        }
    }

    Ok(checks.validated(Some(credentials))?)
}

fn check_credentials(
    provider: BankingProvider,
    input: &Map<String, Value>,
    messages: &[(&str, &str)],
    checks: &mut RawInput,
    credentials: &mut HashMap<&'static str, String>,
) {
    for field in provider.credential_fields() {
        let attribute = field.input.replace('_', " ");
        let message = |rule: &str, default: String| {
            let key = format!("{}.{rule}", field.input);
            messages
                .iter()
                .find(|(name, _)| *name == key)
                .map_or(default, |(_, message)| (*message).to_owned())
        };
        let Some(value) = input.get(field.input).filter(|value| filled(Some(value))) else {
            checks.reject(field.input, &format!("The {attribute} field is required."));
            continue;
        };
        // Laravel checks every rule after `required`: a value that isn't text can still be short.
        let text = value.as_str();
        if text.is_none() {
            checks.reject(field.input, &format!("The {attribute} field must be a string."));
        }
        match field.rule {
            // The message follows the field's rules, not its value: without an `array` rule a list
            // too short is still "characters", though `min` counted its items.
            CredentialRule::Min(min) if laravel_size(value) < min => {
                checks.reject(
                    field.input,
                    &message(
                        "min",
                        format!("The {attribute} field must be at least {min} characters."),
                    ),
                );
            }
            CredentialRule::CoinbaseKeyName if !matches_coinbase_key_name(value) => {
                checks.reject(
                    field.input,
                    &message("regex", format!("The {attribute} field format is invalid.")),
                );
            }
            _ => {}
        }
        if let Some(text) = text {
            credentials.insert(field.input, text.to_owned());
        }
    }
}

/// The size `min` compares for a field without a numeric rule: a list's items, anything else's
/// characters as PHP writes it.
pub fn laravel_size(value: &Value) -> usize {
    match value {
        Value::Array(items) => items.len(),
        Value::Object(fields) => fields.len(),
        other => loose_casts::string(other).unwrap_or_default().chars().count(),
    }
}

/// `regex:` on a text or a number; anything else fails it.
fn matches_coinbase_key_name(value: &Value) -> bool {
    match value {
        Value::String(text) => COINBASE_KEY_NAME.is_match(text),
        Value::Number(number) => COINBASE_KEY_NAME.is_match(&number.to_string()),
        _ => false,
    }
}

/// How one provider connects, as each `OpenBankingConnectController` subclass declares it.
pub struct Provider<'a> {
    pub provider: BankingProvider,
    /// The bank's and the connection's name.
    pub name: &'static str,
    pub logo: Option<&'static str>,
    pub country: &'a str,
    /// What the user reads when the credentials check failed, unless the failure names a
    /// permission the key lacks (`credentialErrorMessage()`).
    pub credential_error: fn(&BankingError) -> &'static str,
}

/// The shared connect flow: the plan gate, the credentials checked by `fetched` (the provider's
/// answer, or why it failed), a 422 when `empty_data_message` finds the answer unusable, then the
/// connection awaiting mapping with the pending accounts `pending_accounts` builds from that
/// answer.
///
/// # Errors
///
/// Building the pending accounts failing as PHP does (a warning turned error), or the database.
pub async fn connect<T>(
    user: &User,
    provider: &Provider<'_>,
    credentials: &HashMap<&'static str, String>,
    fetched: impl Future<Output = Result<T, BankingError>>,
    empty_data_message: impl FnOnce(&T) -> Option<&'static str>,
    pending_accounts: impl FnOnce(&T) -> laravel::Result<Vec<Value>>,
) -> laravel::Result<Response> {
    if blocks_open_banking(user, provider.provider).await? {
        return subscribe_json(user).await;
    }

    let data = match fetched.await {
        Ok(data) => data,
        Err(error) => {
            tracing::warn!(provider = json!(provider.provider).as_str(), error = %error, "OpenBanking credential validation failed");
            let message = match error {
                BankingError::MissingPermission(message) => message,
                error => translate((provider.credential_error)(&error)),
            };
            return Ok((StatusCode::UNPROCESSABLE_ENTITY, Json(json!({ "message": message }))).into_response());
        }
    };
    if let Some(message) = empty_data_message(&data) {
        return Ok((StatusCode::UNPROCESSABLE_ENTITY, Json(json!({ "message": message }))).into_response());
    }

    let bank = public_bank_named(provider.name, provider.logo.map(ToOwned::to_owned)).await?;
    let columns: HashMap<&str, String> = provider
        .provider
        .credential_fields()
        .iter()
        .filter_map(|field| Some((field.column, credentials.get(field.input)?.clone())))
        .collect();
    let mut connection = create!(BankingConnection {
        user_id: user.id,
        provider: provider.provider,
        api_token: columns.get("api_token").cloned(),
        api_secret: columns.get("api_secret").cloned(),
        aspsp_name: provider.name,
        aspsp_country: provider.country,
        aspsp_logo: bank.logo,
        status: BankingConnectionStatus::Pending,
    })
    .await?;
    // Built once the connection exists, as PHP does: a payload it can't read leaves it pending.
    let pending = pending_accounts(&data)?;
    connection
        .update()
        .status(BankingConnectionStatus::AwaitingMapping)
        .pending_accounts_data(Some(Value::Array(pending)))
        .await?;

    response(user, &mut connection).await
}

/// Where the user goes next: the onboarding, with the accounts created and syncing, or the mapping.
async fn response(user: &User, connection: &mut BankingConnection) -> laravel::Result<Response> {
    if !user.is_onboarded() {
        if create_accounts_from_pending(user, connection).await? {
            SyncBankingConnectionJob::queue_for(connection, BankingSyncTrigger::Connect).await?;
        }

        return Ok(Json(json!({
            "redirect_url": crate::http::app_url("/onboarding?step=create-account").await?,
            "connection_id": connection.id,
        }))
        .into_response());
    }

    Ok(Json(json!({
        "redirect_url": crate::http::app_url(&format!("/open-banking/connections/{}/map-accounts", connection.id)).await?,
        "connection_id": connection.id,
    }))
    .into_response())
}

/// `CryptoPortfolioConnectController::buildPendingAccounts()`: the exchange's whole portfolio as
/// one account in the user's currency.
pub fn crypto_portfolio(user: &User, provider: BankingProvider) -> Vec<Value> {
    let provider = serde_json::to_value(provider)
        .ok()
        .and_then(|value| value.as_str().map(ToOwned::to_owned))
        .unwrap_or_default();

    vec![json!({
        "uid": format!("{provider}-portfolio"),
        "currency": user.currency_code,
        "name": "Crypto Portfolio",
    })]
}
