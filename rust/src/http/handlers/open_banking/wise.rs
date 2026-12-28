//! `WiseController`: connecting Wise with a personal API token.

use laravel::model::create;
use laravel::prelude::*;
use serde_json::{Map, Value, json};

use crate::actions::open_banking::{
    blocks_open_banking, create_accounts_from_pending, public_bank_named, subscribe_json,
};
use crate::enums::{BankingConnectionStatus, BankingProvider, BankingSyncTrigger};
use crate::jobs::banking::SyncBankingConnectionJob;
use crate::models::{BankingConnection, User};
use crate::rules::{RawInput, trimmed_object};
use crate::services::banking::wise::{WiseClient, value_type};
use crate::support::loose_casts;

/// `ConnectWiseRequest`: `api_token` `required|string|min:10`, with its own messages.
// @parity form-request:App\Http\Requests\OpenBanking\ConnectWiseRequest
fn validated_token(input: &Map<String, Value>) -> laravel::Result<String> {
    let mut checks = RawInput::default();
    let present = input.get("api_token").filter(|token| crate::rules::filled(Some(token)));
    if present.is_none() {
        checks.reject("api_token", "A Wise API token is required.");
    }
    let token = present.and_then(|token| {
        // Laravel checks every rule: a value that isn't a string can still be too short.
        let text = token.as_str();
        if text.is_none() {
            checks.reject("api_token", "The api token field must be a string.");
        }
        if laravel_length(token) < 10 {
            checks.reject("api_token", "The API token appears to be too short.");
        }
        text
    });

    Ok(checks.validated(token)?.to_owned())
}

/// The size `min` compares for a field without a numeric rule: a list's items, anything else's
/// characters as PHP writes it.
fn laravel_length(value: &Value) -> usize {
    match value {
        Value::Array(items) => items.len(),
        Value::Object(fields) => fields.len(),
        other => loose_casts::string(other).unwrap_or_default().chars().count(),
    }
}

/// Validates a Wise API token and creates the connection awaiting mapping, with a pending account
/// for every currency wallet across the token's profiles, keyed `"{profileId}:{currency}"`. During
/// the onboarding the accounts are created and synced straight away.
// @parity route:POST /open-banking/wise/connect
pub async fn store(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Response> {
    let input = trimmed_object(request.parse()?);
    let api_token = validated_token(&input)?;
    if blocks_open_banking(&user, BankingProvider::Wise).await? {
        return subscribe_json(&user).await;
    }

    let client = WiseClient::new(&api_token);
    let profiles = match client.profiles().await {
        Ok(profiles) => profiles,
        Err(error) => {
            tracing::warn!(error = %error, "Wise credential validation failed");
            return Ok(refusal("Invalid API token or failed to connect to Wise."));
        }
    };

    let pending_accounts = pending_accounts(&client, &profiles).await?;
    if pending_accounts.is_empty() {
        return Ok(refusal("No Wise multi-currency account found for this token."));
    }

    let bank = public_bank_named("Wise", None).await?;
    let mut connection = create!(BankingConnection {
        user_id: user.id,
        provider: BankingProvider::Wise,
        api_token: Some(api_token),
        aspsp_name: "Wise",
        aspsp_country: "GB",
        aspsp_logo: bank.logo,
        status: BankingConnectionStatus::AwaitingMapping,
        pending_accounts_data: Some(Value::Array(pending_accounts)),
    })
    .await?;

    if !user.is_onboarded() {
        if create_accounts_from_pending(&user, &mut connection).await? {
            SyncBankingConnectionJob::queue_for(&connection, BankingSyncTrigger::Connect).await?;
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

fn refusal(message: &str) -> Response {
    (StatusCode::UNPROCESSABLE_ENTITY, Json(json!({ "message": message }))).into_response()
}

/// A pending account for every wallet of every profile. A profile without an id, or whose
/// borderless account can't be read, is skipped.
///
/// # Errors
///
/// PHP's warning when a profile's balances aren't a list.
async fn pending_accounts(client: &WiseClient, profiles: &Value) -> laravel::Result<Vec<Value>> {
    let mut pending = Vec::new();

    for profile in array_items(profiles) {
        let profile_id = &profile["id"];
        if profile_id.is_null() {
            continue;
        }
        let Some(id) = int_argument(profile_id) else {
            tracing::warn!("Failed to load Wise borderless account");
            continue;
        };
        let borderless = match client.borderless_account(id).await {
            Ok(borderless) => borderless,
            Err(error) => {
                tracing::warn!(profile_id = id, error = %error, "Failed to load Wise borderless account");
                continue;
            }
        };

        let label = ucfirst(&match &profile["type"] {
            Value::Null => "account".to_owned(),
            kind => loose_casts::string(kind).ok_or_else(|| laravel::Error::msg("Array to string conversion"))?,
        });
        let balances = match &borderless["balances"] {
            Value::Null => continue,
            balances @ (Value::Array(_) | Value::Object(_)) => balances,
            other => {
                return Err(laravel::Error::msg(format!(
                    "foreach() argument must be of type array|object, {} given",
                    value_type(other)
                )));
            }
        };

        for balance in array_items(balances) {
            let currency = &balance["currency"];
            if currency.is_null() {
                continue;
            }
            let id_text = loose_casts::string(profile_id).unwrap_or_default();
            let currency_text =
                loose_casts::string(currency).ok_or_else(|| laravel::Error::msg("Array to string conversion"))?;
            pending.push(json!({
                "uid": format!("{id_text}:{currency_text}"),
                "currency": currency,
                "name": format!("Wise {label} {currency_text}"),
            }));
        }
    }

    Ok(pending)
}

/// A PHP array's values, nothing for a scalar.
fn array_items(value: &Value) -> Vec<&Value> {
    match value {
        Value::Array(items) => items.iter().collect(),
        Value::Object(fields) => fields.values().collect(),
        _ => Vec::new(),
    }
}

/// The `int` a non-strict PHP call coerces an argument to, or `None` for its type error.
fn int_argument(value: &Value) -> Option<i64> {
    match value {
        Value::Bool(flag) => Some(i64::from(*flag)),
        Value::Number(number) => number.as_i64().or_else(|| {
            #[allow(clippy::cast_possible_truncation, reason = "PHP truncates the float too")]
            number
                .as_f64()
                .filter(|float| float.is_finite())
                .map(|float| float as i64)
        }),
        Value::String(text) => crate::rules::integer_input(text),
        _ => None,
    }
}

fn ucfirst(text: &str) -> String {
    let mut characters = text.chars();
    match characters.next() {
        Some(first) if first.is_ascii_lowercase() => first.to_ascii_uppercase().to_string() + characters.as_str(),
        _ => text.to_owned(),
    }
}
