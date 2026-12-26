//! `BitpandaController`: connecting Bitpanda with an API key. Like every crypto exchange
//! (`CryptoPortfolioConnectController`), it is one aggregated portfolio in the user's currency.

use super::connect::{self, Provider};
use crate::enums::BankingProvider;
use crate::models::User;
use crate::rules::trimmed_object;
use crate::services::banking::bitpanda::BitpandaClient;
use laravel::prelude::*;

/// Validates a Bitpanda API key (`ConnectBitpandaRequest`) against its crypto wallets, and creates
/// the connection awaiting mapping with its one portfolio account.
// @parity route:POST /open-banking/bitpanda/connect
// @parity form-request:App\Http\Requests\OpenBanking\ConnectBitpandaRequest
pub async fn store(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Response> {
    let input = trimmed_object(request.parse()?);
    let credentials = connect::validated_exchange_credentials(BankingProvider::Bitpanda, &input)?;
    let client = BitpandaClient::new(credentials["api_key"].clone());
    let bitpanda = Provider {
        provider: BankingProvider::Bitpanda,
        name: "Bitpanda",
        logo: Some("https://whisper.money/storage/banks/logos/7Y6gl0gaFH1mStJMcUQ9VpgzX1kduyumm0dDhGlf.png"),
        country: &credentials["country"],
        credential_error: |_| "Invalid API key or failed to connect to Bitpanda.",
    };

    connect::connect(
        &user,
        &bitpanda,
        &credentials,
        client.crypto_wallets(),
        |_| None,
        |_| Ok(connect::crypto_portfolio(&user, BankingProvider::Bitpanda)),
    )
    .await
}
