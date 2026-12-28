//! `IndexaCapitalController`: connecting Indexa Capital with a personal API token.

use laravel::prelude::*;
use serde_json::{Value, json};

use super::connect::{self, Provider};
use crate::enums::BankingProvider;
use crate::models::User;
use crate::rules::trimmed_object;
use crate::services::banking::indexa_capital::IndexaCapitalClient;
use crate::services::banking::wise::value_type;
use crate::support::loose_casts;

const INDEXA_CAPITAL: Provider<'static> = Provider {
    provider: BankingProvider::IndexaCapital,
    name: "Indexa Capital",
    logo: Some("/images/banks/logos/indexa-capital.jpg"),
    country: "ES",
    credential_error: |_| "Invalid API token or failed to connect to Indexa Capital.",
};

/// Validates an Indexa Capital API token (`ConnectIndexaCapitalRequest`) and creates the
/// connection awaiting mapping, with a pending account for every portfolio of the token's user.
// @parity route:POST /open-banking/indexa-capital/connect
// @parity form-request:App\Http\Requests\OpenBanking\ConnectIndexaCapitalRequest
pub async fn store(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Response> {
    let input = trimmed_object(request.parse()?);
    let credentials = connect::validated_credentials(BankingProvider::IndexaCapital, &input)?;
    let client = IndexaCapitalClient::new(credentials["api_token"].clone());

    connect::connect(
        &user,
        &INDEXA_CAPITAL,
        &credentials,
        client.user(),
        |_| None,
        pending_accounts,
    )
    .await
}

/// A pending account in euros for every account of the user Indexa returns: a pension plan or an
/// investment portfolio, named after its number. An account without a number is skipped.
///
/// # Errors
///
/// PHP's warnings when the accounts aren't a list or a number isn't text.
fn pending_accounts(user: &Value) -> laravel::Result<Vec<Value>> {
    let accounts: Vec<&Value> = match &user["accounts"] {
        Value::Null => Vec::new(),
        Value::Array(items) => items.iter().collect(),
        Value::Object(fields) => fields.values().collect(),
        other => {
            return Err(laravel::Error::msg(format!(
                "foreach() argument must be of type array|object, {} given",
                value_type(other)
            )));
        }
    };
    let mut pending = Vec::new();

    for account in accounts {
        let number = &account["account_number"];
        if !loose_casts::bool(number) {
            continue;
        }
        let kind = if account["type"] == json!("pension") {
            "Pension Plan"
        } else {
            "Investment Portfolio"
        };
        let number_text =
            loose_casts::string(number).ok_or_else(|| laravel::Error::msg("Array to string conversion"))?;
        pending.push(json!({
            "uid": number,
            "currency": "EUR",
            "name": format!("{kind} ({number_text})"),
        }));
    }

    Ok(pending)
}
