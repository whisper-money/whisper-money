//! `CoinbaseController`: connecting Coinbase with a CDP API key. Like every crypto exchange
//! (`CryptoPortfolioConnectController`), it is one aggregated portfolio in the user's currency.

use serde_json::Value;

use super::connect::{self, Provider};
use crate::enums::BankingProvider;
use crate::models::User;
use crate::rules::trimmed_object;
use crate::services::banking::coinbase::CoinbaseClient;
use laravel::prelude::*;

/// `ConnectCoinbaseRequest::messages()`.
const MESSAGES: [(&str, &str); 2] = [
    (
        "api_key_name.regex",
        "The App Key ID must be a valid UUID (Ed25519) or organizations/{org_id}/apiKeys/{key_id} (ECDSA).",
    ),
    (
        "private_key.min",
        "The Secret looks too short. Paste the full secret from Coinbase.",
    ),
];

/// Checks the Coinbase key (`ConnectCoinbaseRequest`) lists the accounts, and creates the
/// connection awaiting mapping with its one portfolio account.
// @parity route:POST /open-banking/coinbase/connect
// @parity form-request:App\Http\Requests\OpenBanking\ConnectCoinbaseRequest
pub async fn store(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Response> {
    let input = trimmed_object(request.parse()?);
    let credentials = connect::validated_exchange_credentials_with(BankingProvider::Coinbase, &input, &MESSAGES)?;
    let client = CoinbaseClient::new(credentials["api_key_name"].clone(), credentials["private_key"].clone());
    let coinbase = Provider {
        provider: BankingProvider::Coinbase,
        name: "Coinbase",
        logo: Some("https://whisper.money/storage/banks/logos/coinbase.png"),
        country: &credentials["country"],
        credential_error: |_| "Invalid API credentials or failed to connect to Coinbase. Use a view-only key with \"Opt-out of IP allowlisting\" ticked.",
    };
    let fetched = async { client.accounts(None, 1).await.map(|_| Value::Null) };

    connect::connect(
        &user,
        &coinbase,
        &credentials,
        fetched,
        |_| None,
        |_| Ok(connect::crypto_portfolio(&user, BankingProvider::Coinbase)),
    )
    .await
}
