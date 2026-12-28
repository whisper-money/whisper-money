//! `App\Services\Banking\EnableBankingProvider`: Enable Banking's API, signed with a short-lived
//! RS256 JWT, and the classification of what it answers when it fails.
//!
//! Every request goes through `laravel::http::client`, which the tests fake: nothing here may reach
//! the real provider outside production.

use std::sync::LazyLock;

use laravel::http::client::{self, PendingRequest, Response};
use laravel::time::ToSpan;
use regex::Regex;
use ring::signature::RsaKeyPair;
use serde_json::{Value, json};

use super::psu_headers::PsuHeaders;
use super::{AppAuthenticationFailure, BankingError};
use crate::config::services::EnableBanking;
use crate::enums::BankingProvider;
use crate::models::model_date;
use crate::support::{loose_casts, rs256, strings};

const BASE_URL: &str = "https://api.enablebanking.com";

/// The widest transactions window a bank is assumed to serve unattended, and the first rung of the
/// transaction sync's narrowing ladder: anything wider is what an opaque connector refusal is read
/// as being about.
pub const WIDE_WINDOW_DAYS: i64 = 90;

/// One bank of the picker, as `getInstitutions()` lists it.
pub type Institution = Value;

/// Where to send the user to authorize, and the id Enable Banking gave the attempt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Authorization {
    pub url: String,
    pub authorization_id: String,
}

/// A page of transactions as `getTransactions()` hands it over: the decoded body's
/// `transactions` (`[]` when missing) and `continuation_key` (`null` when missing), whatever their
/// type, for the sync to read as PHP does.
#[derive(Debug)]
pub struct TransactionsPage {
    pub transactions: Value,
    pub continuation_key: Value,
}

/// The Enable Banking client, for the app the configuration names.
#[derive(Clone, Debug)]
pub struct EnableBankingProvider {
    app_id: String,
    private_key_path: String,
    psu_headers: Option<PsuHeaders>,
}

impl EnableBankingProvider {
    #[must_use]
    pub fn new(app_id: impl Into<String>, private_key_path: impl Into<String>) -> Self {
        Self {
            app_id: app_id.into(),
            private_key_path: private_key_path.into(),
            psu_headers: None,
        }
    }

    /// The same client, fetching account data as made while the user is online when it is given their
    /// headers, and as a background fetch when it isn't.
    #[must_use]
    pub fn with_psu_headers(self, psu_headers: Option<PsuHeaders>) -> Self {
        Self { psu_headers, ..self }
    }

    /// The client for the configured application. Missing credentials only fail once a request
    /// needs them, as PHP's container builds the provider from whatever the config holds. The key's
    /// path is under the app's base path, absolute or not, as PHP's `base_path()` reads it.
    ///
    /// # Errors
    ///
    /// Fails when a test's config override doesn't deserialize.
    pub async fn configured() -> laravel::Result<Self> {
        let config = EnableBanking::current().await?;

        Ok(Self::new(
            config.app_id.unwrap_or_default(),
            laravel::config()
                .app
                .base_path
                .join(config.private_key_path.unwrap_or_default().trim_start_matches('/'))
                .to_string_lossy(),
        ))
    }

    /// The banks of a country the user can connect.
    ///
    /// # Errors
    ///
    /// A timeout or a 5xx is [`BankingError::Transient`]; any other failure escapes unclassified.
    pub async fn institutions(&self, country: &str) -> Result<Vec<Institution>, BankingError> {
        let request = self
            .client()?
            .get("/aspsps")
            .query([("country", country), ("psu_type", "personal")]);
        let response = translate_outage("institutions", self.send(request).await)?;
        // A body that isn't JSON reads as no banks, as `$response->json('aspsps', [])` does.
        let body: Value = response.json().unwrap_or(Value::Null);
        let aspsps: Vec<&Value> = match body.get("aspsps") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(aspsps)) => aspsps.iter().collect(),
            Some(Value::Object(aspsps)) => aspsps.values().collect(),
            Some(_) => return Err(BankingError::Malformed("the banks are not a list".to_owned())),
        };

        aspsps.into_iter().map(institution).collect()
    }

    /// Starts the user's authorization at their bank. `state` comes back on the callback and is what
    /// ties it to its connection without a session.
    ///
    /// # Errors
    ///
    /// A timeout or a 5xx is [`BankingError::Transient`]; any other failure escapes unclassified.
    pub async fn start_authorization(
        &self,
        aspsp_name: &str,
        country: &str,
        redirect_url: &str,
        state: &str,
    ) -> Result<Authorization, BankingError> {
        let valid_until = laravel::now()
            .checked_add(90.days())
            .expect("three months from now is a time")
            .timestamp();
        let request = self.client()?.post("/auth").json(json!({
            "access": {
                "valid_until": model_date::iso8601(valid_until),
                "balances": true,
                "transactions": true,
            },
            "aspsp": { "name": aspsp_name, "country": country },
            "state": state,
            "redirect_url": redirect_url,
            "psu_type": "personal",
        }));
        let response = translate_outage("authorization", self.send(request).await)?;
        let body: Value = response.json().map_err(BankingError::Http)?;

        Ok(Authorization {
            // Enable Banking answers with an http:// URL, and port 80 on that host never responds, so
            // a browser that has never reached it over TLS (no HSTS cached) hangs on it.
            url: HTTP_SCHEME
                .replace(body["url"].as_str().unwrap_or_default(), "https://")
                .into_owned(),
            authorization_id: loose_casts::string(&body["authorization_id"]).unwrap_or_default(),
        })
    }

    /// Exchanges the callback's code for a session with the user's accounts.
    ///
    /// # Errors
    ///
    /// Any failure, unclassified.
    pub async fn create_session(&self, code: &str) -> Result<Value, BankingError> {
        let request = self.client()?.post("/sessions").json(json!({ "code": code }));

        Ok(self.send(request).await?.json()?)
    }

    /// A page of an account's transactions between two `Y-m-d` dates.
    ///
    /// # Errors
    ///
    /// Classified as the sync job expects: see [`Self::classify_account_failure`].
    pub async fn transactions(
        &self,
        account_id: &str,
        date_from: &str,
        date_to: &str,
        continuation_key: Option<&str>,
        strategy: Option<&str>,
    ) -> Result<TransactionsPage, BankingError> {
        let mut query = vec![("date_from", date_from), ("date_to", date_to)];
        // `if ($continuationKey)`: PHP leaves out a falsy one, `"0"` included.
        let truthy = |value: &&str| !value.is_empty() && *value != "0";
        if let Some(key) = continuation_key.filter(truthy) {
            query.push(("continuation_key", key));
        }
        if let Some(strategy) = strategy.filter(truthy) {
            query.push(("strategy", strategy));
        }
        let request = self
            .account_client()?
            .get("/accounts/{account}/transactions")
            .url_parameters([("account", account_id)])
            .query(query);

        let response = match self.send(request).await {
            Ok(response) => response,
            Err(BankingError::Http(client::Error::Connection(_))) => {
                return Err(transient(
                    "EnableBanking did not respond while fetching account transactions.",
                    None,
                    None,
                    "transactions",
                ));
            }
            Err(BankingError::Http(client::Error::Status(response))) => {
                if is_wrong_period(&response) || is_refused_wide_window(&response, date_from, date_to) {
                    return Err(BankingError::WrongPeriod(
                        "EnableBanking rejected the requested transactions period as too wide.".to_owned(),
                    ));
                }

                return Err(classify_account_failure(response, "transactions"));
            }
            Err(error) => return Err(error),
        };
        // `$response->json()`: a body that isn't JSON decodes to null, an empty page.
        let body: Value = serde_json::from_str(&response.text()).unwrap_or(Value::Null);
        let transactions = &body["transactions"];

        Ok(TransactionsPage {
            transactions: if transactions.is_null() {
                Value::Array(Vec::new())
            } else {
                transactions.clone()
            },
            continuation_key: body["continuation_key"].clone(),
        })
    }

    /// An account's balances.
    ///
    /// # Errors
    ///
    /// Classified as the sync job expects: see [`Self::classify_account_failure`].
    pub async fn balances(&self, account_id: &str) -> Result<Value, BankingError> {
        let request = self
            .account_client()?
            .get("/accounts/{account}/balances")
            .url_parameters([("account", account_id)]);

        match self.send(request).await {
            Ok(response) => Ok(response.json()?),
            Err(BankingError::Http(client::Error::Connection(_))) => Err(transient(
                "EnableBanking did not respond while fetching account balances.",
                None,
                None,
                "balances",
            )),
            Err(BankingError::Http(client::Error::Status(response))) => {
                Err(classify_account_failure(response, "balances"))
            }
            Err(error) => Err(error),
        }
    }

    /// A session's status, access and accounts.
    ///
    /// # Errors
    ///
    /// Any failure, unclassified.
    pub async fn session(&self, session_id: &str) -> Result<Value, BankingError> {
        let request = self
            .client()?
            .get("/sessions/{session}")
            .url_parameters([("session", session_id)])
            // The id is a credential, and a failed request's error, which callers log, names the URL.
            .redact_url();

        Ok(self.send(request).await?.json()?)
    }

    /// One account's details, with its IBAN.
    ///
    /// # Errors
    ///
    /// Any failure, unclassified.
    pub async fn account(&self, account_id: &str) -> Result<Value, BankingError> {
        let request = self
            .account_client()?
            .get("/accounts/{account}/details")
            .url_parameters([("account", account_id)]);

        Ok(self.send(request).await?.json()?)
    }

    /// Revokes a session and the consent behind it.
    ///
    /// # Errors
    ///
    /// Any failure, unclassified.
    pub async fn revoke_session(&self, session_id: &str) -> Result<(), BankingError> {
        let request = self
            .client()?
            .delete("/sessions/{session}")
            .url_parameters([("session", session_id)])
            .redact_url();
        self.send(request).await?;

        Ok(())
    }

    /// The client for the account data endpoints, the only ones Enable Banking reads PSU headers on.
    fn account_client(&self) -> Result<PendingRequest, BankingError> {
        let psu_headers = self.psu_headers.iter().flat_map(|psu| &psu.headers);

        Ok(self.client()?.headers(psu_headers))
    }

    fn client(&self) -> Result<PendingRequest, BankingError> {
        Ok(client::base_url(BASE_URL)
            // PHP also connects within 5 seconds; the client's connect timeout is app-wide (10).
            .timeout(20.seconds())
            .token(self.jwt()?)
            .accept_json())
    }

    /// Sends the request, logging a failed answer as PHP's `throw` callback does: a warning when an
    /// unattended sync expects it, an error otherwise. A refusal of our own credentials is told apart
    /// here, where every call goes through, so no endpoint can pass it off as the user's.
    async fn send(&self, request: PendingRequest) -> Result<Response, BankingError> {
        let response = request.await?;
        if response.successful() {
            return Ok(response);
        }

        let path = url::Url::parse(response.url())
            .map(|url| redact_path(url.path()))
            .unwrap_or_default();
        let body = strings::limit(&response.text(), 500, "...");
        if is_expected_provider_outcome(&response) {
            tracing::warn!(
                status = response.status().as_u16(),
                path,
                body,
                "EnableBanking API error"
            );
        } else {
            tracing::error!(
                status = response.status().as_u16(),
                path,
                body,
                "EnableBanking API error"
            );
        }

        if is_rejected_app_credentials(&response) {
            return Err(BankingError::AppAuthentication(AppAuthenticationFailure {
                status_code: response.status().as_u16(),
                operation: operation_of(&path),
                path,
                response: Some(Box::new(response)),
            }));
        }

        Err(client::Error::Status(Box::new(response)).into())
    }

    /// The bearer token: `{"typ":"JWT","alg":"RS256","kid":<app id>}` over the issuer, audience and
    /// an hour of validity, as `Firebase\JWT\JWT::encode` writes it.
    fn jwt(&self) -> Result<String, BankingError> {
        let now = laravel::now().timestamp().as_second();
        let header = json!({ "typ": "JWT", "alg": "RS256", "kid": self.app_id });
        let claims = json!({
            "iss": "enablebanking.com",
            "aud": "api.enablebanking.com",
            "iat": now,
            "exp": now + 3600,
        });
        let key = signing_key(&self.private_key_path)?;

        rs256::jwt(&key, &header.to_string(), &claims.to_string())
            .ok_or_else(|| key_error("the private key could not sign the token"))
    }
}

static HTTP_SCHEME: LazyLock<Regex> = LazyLock::new(|| Regex::new("(?i)^http://").expect("a valid pattern"));
static ID_SEGMENT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new("/(accounts|sessions)/[^/]+").expect("a valid pattern"));

fn signing_key(path: &str) -> Result<RsaKeyPair, BankingError> {
    let pem = std::fs::read_to_string(path).map_err(|_| key_error("the private key file can't be read"))?;

    rs256::private_key(&pem).ok_or_else(|| key_error("the private key is not an RSA key in PEM"))
}

fn key_error(reason: &str) -> BankingError {
    BankingError::Configuration(format!("EnableBanking JWT: {reason}"))
}

/// A request a user is waiting on: a timeout or a 5xx is the provider being down, which the
/// controllers answer with "try again in a moment". Every other failure is left as it is.
fn translate_outage(operation: &str, result: Result<Response, BankingError>) -> Result<Response, BankingError> {
    match result {
        Ok(response) => Ok(response),
        Err(BankingError::Http(client::Error::Connection(_))) => Err(transient(
            format!("EnableBanking did not respond to the {operation} request."),
            None,
            None,
            operation,
        )),
        Err(BankingError::Http(client::Error::Status(response))) if response.status().as_u16() >= 500 => {
            Err(transient(
                format!("EnableBanking could not serve the {operation} request right now."),
                Some(&response),
                None,
                operation,
            ))
        }
        Err(error) => Err(error),
    }
}

/// `rethrowRequestFailure`: a failed account request as the classified error the sync expects.
fn classify_account_failure(response: Box<Response>, operation: &'static str) -> BankingError {
    let status = response.status().as_u16();

    if requires_reconnect(&response) {
        return BankingError::ExpiredSession(format!(
            "EnableBanking needs the user to reconnect before it will serve account {operation}."
        ));
    }
    if is_inaccessible_account(&response) {
        return BankingError::InaccessibleAccount(format!(
            "EnableBanking account is no longer accessible while fetching {operation}."
        ));
    }
    if status >= 500 || is_psu_action_required(&response) || is_missing_psu_header(&response) {
        return transient(
            format!("EnableBanking could not serve account {operation} right now."),
            Some(&response),
            detail_error_name(&response),
            operation,
        );
    }
    if is_aspsp_error(&response) {
        return transient(
            format!("EnableBanking bank connector failed while fetching account {operation}."),
            Some(&response),
            error_body(&response)["error"].as_str().map(ToOwned::to_owned),
            operation,
        );
    }

    BankingError::Request { response, operation }
}

/// A failure an unattended sync expects, logged as a warning rather than an error.
fn is_expected_provider_outcome(response: &Response) -> bool {
    is_aspsp_error(response)
        || requires_reconnect(response)
        || is_psu_action_required(response)
        || response.status() == 429
        || is_wrong_period(response)
}

fn is_aspsp_error(response: &Response) -> bool {
    response.status() == 400 && error_body(response)["error"] == "ASPSP_ERROR"
}

/// The session is gone: the consent lapsed (`EXPIRED_SESSION`) or the session was revoked or
/// superseded (`CLOSED_SESSION`).
fn requires_reconnect(response: &Response) -> bool {
    response.status() == 401
        && matches!(
            error_body(response)["error"].as_str(),
            Some("EXPIRED_SESSION" | "CLOSED_SESSION")
        )
}

/// Enable Banking refused us rather than the user: a 401 or 403 that is neither a session to renew
/// nor a bank asking for the user.
fn is_rejected_app_credentials(response: &Response) -> bool {
    matches!(response.status().as_u16(), 401 | 403)
        && !requires_reconnect(response)
        && !is_psu_action_required(response)
}

/// The operation a redacted path names, in the words the classified failures use.
fn operation_of(path: &str) -> Option<String> {
    path.rsplit('/')
        .find(|segment| !segment.is_empty() && *segment != "{id}")
        .map(ToOwned::to_owned)
}

/// The bank asked for the user to be present. Read as transient, never as a reconnect: expiring a
/// connection is a one-way door, and the bursts seen so far were the provider faulting.
fn is_psu_action_required(response: &Response) -> bool {
    response.status() == 403 && detail_error_name(response).as_deref() == Some("PsuActionRequiredException")
}

/// The bank wanted a PSU header an online fetch didn't carry: its `required_psu_headers` changed after
/// we cached them. Ours to fix, so transient, which never spends the connection's retry budget.
fn is_missing_psu_header(response: &Response) -> bool {
    response.status() == 422 && error_body(response)["error"] == "PSU_HEADER_NOT_PROVIDED"
}

fn is_inaccessible_account(response: &Response) -> bool {
    response.status() == 400 && detail_error_name(response).as_deref() == Some("AccountNotAccessibleException")
}

fn detail_error_name(response: &Response) -> Option<String> {
    let body = error_body(response);
    let detail = body.get("detail")?;
    if !(detail.is_object() || detail.is_array()) {
        return None;
    }

    detail.get("error_name").and_then(Value::as_str).map(ToOwned::to_owned)
}

/// "Wrong transactions period requested": a 422 whose message names the period.
fn is_wrong_period(response: &Response) -> bool {
    response.status() == 422
        && error_body(response)["message"]
            .as_str()
            .is_some_and(|message| message.to_lowercase().contains("period"))
}

/// An opaque connector failure answering a window wider than banks behind Redsys serve. The retry
/// at [`WIDE_WINDOW_DAYS`] can only classify as an ordinary connector failure, so it costs one
/// extra request at most.
fn is_refused_wide_window(response: &Response, date_from: &str, date_to: &str) -> bool {
    let Ok(to) = date_to.parse::<laravel::time::civil::Date>() else {
        return false;
    };
    let Ok(widest) = to.checked_sub(WIDE_WINDOW_DAYS.days()) else {
        return false;
    };

    // `Y-m-d`, where string order is date order.
    is_aspsp_error(response) && date_from < widest.to_string().as_str()
}

fn error_body(response: &Response) -> Value {
    match response.json::<Value>() {
        Ok(body @ (Value::Object(_) | Value::Array(_))) => body,
        _ => Value::Null,
    }
}

/// The failed endpoint's path without the bank's account and session ids, which are a handle on a
/// real person's account.
fn redact_path(path: &str) -> String {
    ID_SEGMENT.replace_all(path, "/$1/{id}").into_owned()
}

/// A failure of Enable Banking worth retrying later.
fn transient(
    message: impl Into<String>,
    response: Option<&Response>,
    provider_code: Option<String>,
    operation: &str,
) -> BankingError {
    BankingError::transient("enablebanking", message, response, provider_code, operation)
}

/// A bank of `/aspsps` as the picker lists it. One without a name or a country, or not a bank at
/// all, fails the list, as PHP's `$aspsp['name']` and `isBetaBank(string …)` do.
fn institution(aspsp: &Value) -> Result<Institution, BankingError> {
    let malformed = || BankingError::Malformed("a bank of the list has no name or country".to_owned());
    let fields = aspsp.as_object().ok_or_else(malformed)?;
    let name = fields.get("name").and_then(Value::as_str).ok_or_else(malformed)?;
    let country = fields.get("country").ok_or_else(malformed)?;
    if !(country.is_string() || country.is_null()) {
        return Err(malformed());
    }

    Ok(json!({
        "name": name,
        "country": country,
        "logo": fields.get("logo").cloned().unwrap_or(Value::Null),
        "maximum_consent_validity": fields.get("maximum_consent_validity").cloned().unwrap_or(Value::Null),
        // What the bank must see before it counts a fetch as made with the user online.
        "required_psu_headers": fields.get("required_psu_headers").filter(|headers| !headers.is_null()).cloned()
            .unwrap_or_else(|| json!([])),
        // Our curated list, not the provider's `beta` flag: see `banking.beta_banks`.
        "beta": BankingProvider::EnableBanking.is_beta_bank(name, country.as_str()),
    }))
}

#[cfg(test)]
mod tests {
    use super::{operation_of, redact_path};

    #[test]
    fn paths_keep_their_shape_without_the_ids() {
        assert_eq!(
            redact_path("/accounts/1a2b/transactions"),
            "/accounts/{id}/transactions"
        );
        assert_eq!(redact_path("/sessions/abc"), "/sessions/{id}");
        assert_eq!(redact_path("/aspsps"), "/aspsps");
        assert_eq!(
            operation_of("/accounts/{id}/transactions").as_deref(),
            Some("transactions")
        );
        assert_eq!(operation_of("/sessions/{id}").as_deref(), Some("sessions"));
    }
}
