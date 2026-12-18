//! `AuthorizationController`'s `store`, `reauthorize` and `reconnect`: sending the user to their
//! bank to authorize a connection, or to renew its consent.

use laravel::model::{create, update};
use laravel::prelude::*;
use serde_json::{Map, Value, json};

use super::unavailable;
use crate::actions::open_banking::{blocks_open_banking, subscribe_json, subscribe_redirect};
use crate::config::services::EnableBanking;
use crate::enums::{BankingConnectionStatus, BankingProvider};
use crate::models::{BankingConnection, User};
use crate::rules::{RawInput, trimmed_object};
use crate::services::banking::enable_banking::{Authorization, EnableBankingProvider};
use crate::services::banking::{BankingError, TransientFailure};

/// `StartAuthorizationRequest`: `aspsp_name` `required|string`, `country` `required|string|size:2`,
/// `logo` `nullable|string|url`.
// @parity form-request:App\Http\Requests\OpenBanking\StartAuthorizationRequest
fn validated_start(input: &Map<String, Value>) -> laravel::Result<(String, String, Option<String>)> {
    let mut checks = RawInput::default();
    let aspsp_name = checks
        .required("aspsp_name", input.get("aspsp_name"))
        .and_then(|value| checks.text("aspsp_name", value, usize::MAX));
    let country = checks.sized_text("country", input.get("country"), 2);
    let logo = match input.get("logo") {
        None | Some(Value::Null) => Some(None),
        Some(value) => checks.text("logo", value, usize::MAX).and_then(|logo| {
            if crate::rules::is_url(logo) {
                Some(Some(logo))
            } else {
                checks.reject("logo", "The logo field must be a valid URL.");
                None
            }
        }),
    };
    let ((aspsp_name, country), logo) = checks.validated(aspsp_name.zip(country).zip(logo))?;

    Ok((aspsp_name.to_owned(), country.to_owned(), logo.map(ToOwned::to_owned)))
}

/// Starts a new connection: the bank's authorization page to send the user to, and the pending
/// connection the callback will complete.
// @parity route:POST /open-banking/authorize
pub async fn store(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Response> {
    let input = trimmed_object(request.parse()?);
    let (aspsp_name, country, logo) = validated_start(&input)?;
    if blocks_open_banking(&user, BankingProvider::EnableBanking).await? {
        return subscribe_json(&user).await;
    }
    let state_token = laravel::str::random(40);

    let Some(authorization) = start(&aspsp_name, &country, &state_token).await? else {
        return Ok(unavailable("message"));
    };

    let connection = create!(BankingConnection {
        user_id: user.id,
        provider: BankingProvider::EnableBanking,
        authorization_id: Some(authorization.authorization_id),
        state_token: Some(state_token),
        aspsp_name: aspsp_name,
        aspsp_country: country,
        aspsp_logo: logo,
        status: BankingConnectionStatus::Pending,
    })
    .await?;

    Ok(Json(json!({
        "redirect_url": authorization.url,
        "connection_id": connection.id,
    }))
    .into_response())
}

/// Renews the consent of one of the user's Enable Banking connections, answering where to send
/// them.
// @parity route:POST /open-banking/connections/{connection}/reauthorize
pub async fn reauthorize(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Response> {
    let mut connection: BankingConnection = request.model("connection").await?;
    owned(&user, &connection)?;
    if blocks_open_banking(&user, BankingProvider::EnableBanking).await? {
        return subscribe_json(&user).await;
    }

    Ok(match start_reauthorization(&mut connection).await? {
        Ok(authorization) => Json(json!({
            "redirect_url": authorization.url,
            "connection_id": connection.id,
        }))
        .into_response(),
        Err(Refusal::Ineligible(refusal)) => {
            (StatusCode::UNPROCESSABLE_ENTITY, Json(json!({ "error": refusal }))).into_response()
        }
        Err(Refusal::Unavailable) => unavailable("error"),
    })
}

/// The same renewal from an email or a link: straight to the bank, or back to the connections page
/// with what went wrong.
// @parity route:GET /open-banking/connections/{connection}/reconnect
pub async fn reconnect(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Response> {
    let mut connection: BankingConnection = request.model("connection").await?;
    owned(&user, &connection)?;
    if blocks_open_banking(&user, BankingProvider::EnableBanking).await? {
        return subscribe_redirect(&user).await;
    }

    let refusal = match start_reauthorization(&mut connection).await? {
        Ok(authorization) => return Ok(Redirect::to(authorization.url).into_response()),
        Err(Refusal::Ineligible(refusal)) => refusal.to_owned(),
        Err(Refusal::Unavailable) => TransientFailure::user_message(),
    };

    Ok(Redirect::to(laravel::url::to("/settings/connections"))
        .with("error", refusal)
        .into_response())
}

/// A 403 for someone else's connection.
fn owned(user: &User, connection: &BankingConnection) -> laravel::Result<()> {
    if connection.user_id != user.id {
        // PHP's bare `abort(403)`: no message.
        return Err(laravel::abort_with(403, ""));
    }

    Ok(())
}

/// Why a connection's consent can't be renewed right now.
enum Refusal {
    /// The connection isn't one that can be renewed: the message, which PHP leaves untranslated.
    Ineligible(&'static str),
    /// The provider is down.
    Unavailable,
}

/// Starts an authorization at the bank, or `None` when the provider is down.
async fn start(aspsp_name: &str, country: &str, state_token: &str) -> laravel::Result<Option<Authorization>> {
    let redirect_url = EnableBanking::current().await?.redirect_url.unwrap_or_default();
    let started = EnableBankingProvider::configured()
        .await?
        .start_authorization(aspsp_name, country, &redirect_url, state_token)
        .await;

    match started {
        Ok(authorization) => Ok(Some(authorization)),
        Err(BankingError::Transient(_)) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

/// Starts a new authorization for an existing connection, or says why it can't be renewed.
///
/// Active ones are renewable so a healthy consent can be renewed before it lapses; a healthy one
/// stays Active meanwhile, so abandoning the flow at the bank leaves it working. A Pending one with
/// accounts is a reconnect the user left at the bank, stuck for good without this.
async fn start_reauthorization(connection: &mut BankingConnection) -> laravel::Result<Result<Authorization, Refusal>> {
    if connection.provider != BankingProvider::EnableBanking {
        return Ok(Err(Refusal::Ineligible(
            "Only EnableBanking connections can be re-authorized.",
        )));
    }

    let renewable = connection.is_active()
        || connection.is_expired()
        || connection.status == BankingConnectionStatus::Error
        || (connection.status == BankingConnectionStatus::Pending && connection.accounts().exists().await?);
    if !renewable {
        return Ok(Err(Refusal::Ineligible(
            "Only active, error, expired or unfinished reconnects can be re-authorized.",
        )));
    }

    let state_token = laravel::str::random(40);
    let Some(authorization) = start(&connection.aspsp_name, &connection.aspsp_country, &state_token).await? else {
        return Ok(Err(Refusal::Unavailable));
    };
    let status = if connection.is_active() {
        BankingConnectionStatus::Active
    } else {
        BankingConnectionStatus::Pending
    };
    update!(connection {
        authorization_id: Some(authorization.authorization_id.clone()),
        state_token: Some(state_token),
        status: status,
        error_message: None::<String>,
    })
    .await?;

    Ok(Ok(authorization))
}
