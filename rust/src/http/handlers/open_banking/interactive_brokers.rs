//! `InteractiveBrokersController`: connecting Interactive Brokers with a Flex token and query.

use laravel::prelude::*;
use serde_json::{Value, json};

use super::connect::{self, Provider};
use crate::enums::BankingProvider;
use crate::models::User;
use crate::rules::trimmed_object;
use crate::services::banking::BankingError;
use crate::services::banking::interactive_brokers::{FlexStatement, InteractiveBrokersClient};

const INTERACTIVE_BROKERS: Provider = Provider {
    provider: BankingProvider::InteractiveBrokers,
    name: "Interactive Brokers",
    logo: Some("/images/banks/logos/interactive-brokers.png"),
    country: "US",
    credential_error,
};

/// Validates the Flex credentials (`ConnectInteractiveBrokersRequest`) and creates the connection
/// awaiting mapping, with a pending account for every account of the statement.
// @parity route:POST /open-banking/interactive-brokers/connect
// @parity form-request:App\Http\Requests\OpenBanking\ConnectInteractiveBrokersRequest
pub async fn store(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Response> {
    let input = trimmed_object(request.parse()?);
    let credentials = connect::validated_credentials(BankingProvider::InteractiveBrokers, &input)?;
    let client = InteractiveBrokersClient::new(credentials["token"].clone(), credentials["query_id"].clone());

    connect::connect(
        &user,
        &INTERACTIVE_BROKERS,
        &credentials,
        client.fetch_statement(),
        empty_statement_message,
        pending_accounts,
    )
    .await
}

/// A Flex failure as something the user can act on: the credentials, IB throttling, or a statement
/// still being generated.
fn credential_error(error: &BankingError) -> &'static str {
    match error.failed_reply().map(|reply| reply.status()) {
        Some(429) => "Interactive Brokers is rate limiting requests. Please wait a few minutes and try again.",
        Some(_) => "Invalid Flex token or query ID, or failed to connect to Interactive Brokers.",
        None if error.is_transient() => {
            "Interactive Brokers is still preparing your statement. Please try again in a moment."
        }
        None => "Invalid Flex token or query ID, or failed to connect to Interactive Brokers.",
    }
}

fn empty_statement_message(statement: &FlexStatement) -> Option<&'static str> {
    statement
        .is_empty()
        .then_some("No accounts found in the Flex statement. Check that your Flex Query includes the NAV section.")
}

/// A pending account for every account of the statement, in its currency (dollars when the
/// statement doesn't say).
#[allow(clippy::unnecessary_wraps, reason = "the shape `connect` takes")]
fn pending_accounts(statement: &FlexStatement) -> laravel::Result<Vec<Value>> {
    Ok(statement
        .values()
        .map(|account| {
            let currency = if account.currency.is_empty() {
                "USD"
            } else {
                account.currency.as_str()
            };
            json!({
                "uid": account.account_id,
                "currency": currency,
                "name": format!("Interactive Brokers ({})", account.account_id),
            })
        })
        .collect())
}
