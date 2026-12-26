//! `KrakenController`: connecting Kraken with an API key and secret. Like every crypto exchange
//! (`CryptoPortfolioConnectController`), it is one aggregated portfolio in the user's currency.

use serde_json::Value;

use super::connect::{self, Provider};
use crate::enums::BankingProvider;
use crate::models::User;
use crate::rules::trimmed_object;
use crate::services::banking::kraken::KrakenClient;
use laravel::prelude::*;

/// Checks the Kraken key (`ConnectKrakenRequest`) carries the permissions the sync needs, and
/// creates the connection awaiting mapping with its one portfolio account. A missing permission is
/// named to the user.
// @parity route:POST /open-banking/kraken/connect
// @parity form-request:App\Http\Requests\OpenBanking\ConnectKrakenRequest
pub async fn store(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Response> {
    let input = trimmed_object(request.parse()?);
    let credentials = connect::validated_exchange_credentials(BankingProvider::Kraken, &input)?;
    let client = KrakenClient::new(credentials["api_key"].clone(), credentials["api_secret"].clone());
    let kraken = Provider {
        provider: BankingProvider::Kraken,
        name: "Kraken",
        logo: Some("/images/banks/logos/kraken.png"),
        country: &credentials["country"],
        credential_error: |_| "Invalid API key or failed to connect to Kraken.",
    };
    let verified = async { client.verify_permissions().await.map(|()| Value::Null) };

    connect::connect(
        &user,
        &kraken,
        &credentials,
        verified,
        |_| None,
        |_| Ok(connect::crypto_portfolio(&user, BankingProvider::Kraken)),
    )
    .await
}
