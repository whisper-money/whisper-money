//! `BinanceController`: connecting Binance with an API key and secret. Like every crypto exchange
//! (`CryptoPortfolioConnectController`), it is one aggregated portfolio in the user's currency.

use serde_json::Value;

use super::connect::{self, Provider};
use crate::enums::BankingProvider;
use crate::models::User;
use crate::rules::trimmed_object;
use crate::services::banking::binance::BinanceClient;
use laravel::prelude::*;

/// Checks the Binance key (`ConnectBinanceRequest`) reads the account, and creates the connection
/// awaiting mapping with its one portfolio account.
// @parity route:POST /open-banking/binance/connect
// @parity form-request:App\Http\Requests\OpenBanking\ConnectBinanceRequest
pub async fn store(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Response> {
    let input = trimmed_object(request.parse()?);
    let credentials = connect::validated_exchange_credentials(BankingProvider::Binance, &input)?;
    let client = BinanceClient::new(credentials["api_key"].clone(), credentials["api_secret"].clone());
    let binance = Provider {
        provider: BankingProvider::Binance,
        name: "Binance",
        logo: Some("https://whisper.money/storage/banks/logos/t1h5rqi19dJTPl6ZadziPjNwm0lrcdTFBRzB3iCy.png"),
        country: &credentials["country"],
        credential_error: |_| "Invalid API credentials or failed to connect to Binance.",
    };
    let fetched = async { client.account().await.map(|_| Value::Null) };

    connect::connect(
        &user,
        &binance,
        &credentials,
        fetched,
        |_| None,
        |_| Ok(connect::crypto_portfolio(&user, BankingProvider::Binance)),
    )
    .await
}
