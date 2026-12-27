//! The screen where a user lets an app into their account, and their answer: Passport's
//! authorization controllers with the app's rules on top. A request never asks for both surfaces,
//! and one the user may not approve is never approved, silently or by hand.

use laravel::auth::Auth;
use laravel::db::{self, col};
use laravel::prelude::*;
use laravel::session::Session;
use laravel::view::{data, view};
use serde_json::{Value, json};
use subtle::ConstantTimeEq;

use crate::enums::{OAuthApprovalRefusal, OAuthScope};
use crate::http::current_user;
use crate::http::middleware::{appearance, current_language, turn_away_guest};
use crate::locale::Translations;
use crate::models::User;
use crate::models::concerns::SoftDeletes;
use crate::parity;
use crate::services::connected_apps::{redirect_target, verified_name_for};
use crate::services::oauth::authorization::AuthorizationRequest;
use crate::services::oauth::clients::Client;
use crate::services::oauth::parameters::Parameters;
use crate::services::oauth::refusal::{Failure, found};
use crate::services::oauth::transient_token;

/// The session keys of the request the user is deciding on, and of the token its screen posts back.
const PENDING_REQUEST: &str = "authRequest";
const PENDING_TOKEN: &str = "authToken";

/// The session key that tells a user who just signed in again, as `prompt=login` asks, from one who
/// still has to.
const PROMPTED_FOR_LOGIN: &str = "promptedForLogin";

// Passport signs in on the `web` guard here, the only session guard there is.
// @parity config:passport.guard
// @parity route:GET /oauth/authorize
pub async fn show(auth: Auth<User>, request: Request) -> laravel::Result<Response> {
    match authorize(&auth, &request).await {
        Ok(response) => Ok(response),
        Err(failure) => failure.into_response(request.header("authorization")),
    }
}

async fn authorize(auth: &Auth<User>, request: &Request) -> Result<Response, Failure> {
    let parameters = Parameters::of_query(request);
    let (authorization, client) = AuthorizationRequest::validate(&parameters).await?;
    let prompt = parameters.get("prompt").ok().flatten().unwrap_or_default();
    let asks_for = |wanted: &str| prompt.split(' ').any(|value| value == wanted);
    let silent = asks_for("none");
    let session = request.session()?;

    let Some(user) = current_user(request).await?.filter(|user| !user.is_deleted()) else {
        if silent {
            return Err(authorization.login_required().into());
        }
        return prompt_for_login(request, session).await;
    };
    if !silent && asks_for("login") && !session.get::<bool>(PROMPTED_FOR_LOGIN).unwrap_or(false) {
        auth.logout().await?;
        let response = prompt_for_login(request, session).await?;

        return Ok(transient_token::forget(request, response));
    }
    session.forget(PROMPTED_FOR_LOGIN);

    if OAuthScope::spans_surfaces(&authorization.scopes) {
        return Err(authorization
            .failed(
                "invalid_scope",
                "Request either the mcp:use or the api:use scope, not both.",
            )
            .into());
    }

    let refusal = authorization.surface().approval_refusal_for(&user).await?;
    let may_skip_the_screen = silent || !asks_for("consent");
    if may_skip_the_screen && refusal.is_none() && has_granted(&user, &authorization).await? {
        return Ok(found(&authorization.approved_by(&user.id.to_string()).await?)?);
    }
    if silent {
        return Err(authorization.consent_required().into());
    }

    let token = laravel::str::random(16);
    session.put(PENDING_TOKEN, &token);
    session.put(PENDING_REQUEST, &authorization);

    Ok(consent_screen(&Consent {
        user: &user,
        client: &client,
        surface: authorization.surface(),
        refusal,
        redirect_uri: authorization
            .redirect_uri
            .as_ref()
            .or_else(|| client.redirect_uris.first()),
        token: &token,
    })
    .await?)
}

async fn prompt_for_login(request: &Request, session: &Session) -> Result<Response, Failure> {
    session.put(PROMPTED_FOR_LOGIN, true);

    Ok(turn_away_guest(request).await?)
}

/// `hasGrantedScopes()`: whether the client's live tokens for this user already cover the scopes.
async fn has_granted(user: &User, authorization: &AuthorizationRequest) -> laravel::Result<bool> {
    let held: Vec<Option<String>> = db::table("oauth_access_tokens")
        .filter(
            col("client_id").eq(authorization.client_id.as_str())
                & col("user_id").eq(user.id)
                & col("revoked").eq(false)
                & col("expires_at").gt(laravel::now().timestamp()),
        )
        .pluck("scopes")
        .await?;
    let granted: Vec<String> = held
        .iter()
        .flatten()
        .filter_map(|scopes| serde_json::from_str::<Vec<String>>(scopes).ok())
        .flatten()
        .collect();

    // The wildcard isn't a scope a user is asked for.
    Ok(!held.is_empty()
        && authorization
            .scopes
            .iter()
            .filter(|scope| *scope != "*")
            .all(|scope| granted.contains(scope)))
}

/// Approves the request and sends the user back to the app with a code.
// @parity route:POST /oauth/authorize
pub async fn store(session: Session, request: Request) -> laravel::Result<Response> {
    let authorization = pending_request(&session, &request)?;
    let user = current_user(&request).await?.ok_or_else(|| laravel::abort(401))?;

    if authorization.surface().approval_refusal_for(&user).await?.is_some() {
        let refusal = authorization.failed(
            "access_denied",
            "This account cannot authorize apps to use the Whisper Money API.",
        );

        return Failure::from(refusal).into_response(None);
    }

    found(&authorization.approved_by(&user.id.to_string()).await?)
}

/// Turns the app away.
// @parity route:DELETE /oauth/authorize
pub async fn destroy(session: Session, request: Request) -> laravel::Result<Response> {
    Failure::from(pending_request(&session, &request)?.denied()).into_response(None)
}

/// The request the posted screen was for (`getAuthRequestFromSession()`), which can be answered once.
/// A screen that isn't the last one shown answers nothing, and drops the pending request.
fn pending_request(session: &Session, request: &Request) -> laravel::Result<AuthorizationRequest> {
    let expected = session.pull::<String>(PENDING_TOKEN).unwrap_or_default();
    let pending = session.pull::<AuthorizationRequest>(PENDING_REQUEST);
    let input: serde_json::Map<String, Value> = request.parse().unwrap_or_default();
    let sent = input.get("auth_token").and_then(Value::as_str).unwrap_or_default();

    if sent.is_empty() || !bool::from(sent.as_bytes().ct_eq(expected.as_bytes())) {
        return Err(laravel::abort_with(
            403,
            "The provided auth token for the request is different from the session auth token.",
        ));
    }

    pending.ok_or_else(|| laravel::Error::msg("Authorization request was not present in the session."))
}

struct Consent<'a> {
    user: &'a User,
    client: &'a Client,
    surface: OAuthScope,
    refusal: Option<OAuthApprovalRefusal>,
    redirect_uri: Option<&'a String>,
    token: &'a str,
}

/// `OAuthConsentResponse`: worded for the surface requested and naming where approving sends the
/// user, the one thing an app can't fake. A client whose redirects only reach a verified app goes by
/// that app's name; any other is flagged. A user who may not approve sees why instead of the button.
// @parity config:mcp.verified_apps
async fn consent_screen(consent: &Consent<'_>) -> laravel::Result<Response> {
    let app: String = parity::config("app.name", || laravel::config().app.name.clone()).await?;
    let verified = verified_name_for(&consent.client.redirect_uris);
    let client = verified.unwrap_or(&consent.client.name);
    let target = consent.redirect_uri.map(|uri| redirect_target(uri));
    let language = current_language();
    let lines = Translations::of(&language);
    let named = |key: &str| lines.line_with(key, &[("client", client), ("app", &app)]);

    let (intro, reads, writes, limits) = match consent.surface {
        OAuthScope::Api => (
            ":client wants to use the :app API with your account, with read and write access to your finances.",
            "Read your accounts, balances, transactions, categories, budgets and savings goals.",
            "Create, edit and delete your accounts, transactions, categories, labels, budgets and automation rules.",
            "Transactions synced from your bank cannot be edited or deleted. You can disconnect the app at any time in Settings → API.",
        ),
        OAuthScope::Mcp => (
            ":client wants to connect your AI assistant to :app, with read and write access to your finances.",
            "Read and analyse your transactions, balances, categories and spending.",
            "Create, edit and delete transactions, categories, labels and automation rules.",
            "Transactions synced from your bank cannot be edited or deleted. You can disconnect it at any time in Settings → AI Connector.",
        ),
    };
    let warning = match &target {
        Some(domain) => lines.line_with(
            "This app has not been reviewed by Whisper Money, and anyone can give an app any name. Only continue if you trust :domain.",
            &[("domain", domain)],
        ),
        None => lines.get(
            "This app has not been reviewed by Whisper Money, and anyone can give an app any name. Only continue if you trust it.",
        ),
    };
    let text = json!({
        "title": named("Connect to :app"),
        "heading": named("Connect :client to :app"),
        "verified": lines.get("Verified"),
        "intro": named(intro),
        "sent_to": lines.get("After you approve, you are sent to"),
        "unverified": lines.get("Unverified app"),
        "warning": warning,
        "access": lines.get("It gets read and write access to your finances:"),
        "reads": lines.get(reads),
        "writes": lines.get(writes),
        "limits": lines.get(limits),
        "signed_in_as": lines.get("Signed in as"),
        "see_plans": lines.get("See plans"),
        "cancel": lines.get("Cancel"),
        "connect": lines.get("Connect"),
        "connecting": lines.get("Connecting…"),
    });
    let refusal = consent.refusal.map(|refusal| {
        json!({
            "title": refusal.title(),
            "message": refusal.message(),
            "offers_plans": refusal == OAuthApprovalRefusal::PlanRequired,
        })
    });

    Ok(view(
        "rust::oauth.authorize",
        data! {
            lang => language.replace('_', "-"),
            appearance => appearance(),
            text => text,
            is_verified => verified.is_some(),
            redirect_target => target,
            email => consent.user.email.to_string(),
            refusal => refusal,
            plans_url => laravel::url::to("/subscribe"),
            decision_url => laravel::url::to("/oauth/authorize"),
            client_id => consent.client.id,
            auth_token => consent.token,
        },
    )
    .into_response())
}
