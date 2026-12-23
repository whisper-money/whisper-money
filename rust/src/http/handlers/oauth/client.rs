//! Where an app registers itself before it signs a user in (RFC 7591): laravel/mcp's
//! `OAuthRegisterController`, under the redirect rules of `App\Http\Controllers\OAuth\RegisterController`.

use laravel::prelude::*;
use serde_json::{Value, json};

use crate::enums::OAuthScope;
use crate::http::handlers::api_v1::input::{ApiInput, Rule, Validator};
use crate::rules::is_url;
use crate::services::oauth::registration::{self, GRANT_TYPES, is_allowed_redirect_uri, is_permitted_redirect_uri};

// @parity route:POST /oauth/register
pub async fn store(mut request: Request) -> laravel::Result<Response> {
    let input = ApiInput::read(&mut request).await?;
    if let Some(key) = unpermitted_redirect_uri(input.get("redirect_uris")) {
        return Ok(refused(
            "invalid_redirect_uri",
            &format!("redirect_uris.{key} is not a permitted redirect domain."),
        ));
    }
    if let Some(refusal) = refusal(&input) {
        return Ok(refusal);
    }

    let redirect_uris = as_php_list(input.get("redirect_uris").cloned().unwrap_or_default());
    let name = input.text("client_name").or_else(|| input.text("name"));
    let id = match registration::register(name, &redirect_uris).await {
        Ok(id) => id,
        Err(error) => {
            laravel::report(error);

            return Ok(answer(
                StatusCode::INTERNAL_SERVER_ERROR,
                json!({ "error": "server_error", "error_description": "The client could not be registered." }),
            ));
        }
    };

    Ok(answer(
        StatusCode::CREATED,
        json!({
            "client_id": id,
            "grant_types": GRANT_TYPES,
            "response_types": ["code"],
            "redirect_uris": redirect_uris,
            "scope": OAuthScope::Mcp.value(),
            "token_endpoint_auth_method": "none",
        }),
    ))
}

/// A form's `redirect_uris[0]=…` as the list it is in PHP, where it reads as an object here.
fn as_php_list(uris: Value) -> Value {
    let Value::Object(fields) = &uris else {
        return uris;
    };

    (0..fields.len())
        .map(|index| fields.get(&index.to_string()).cloned())
        .collect::<Option<Vec<_>>>()
        .map_or_else(|| uris.clone(), Value::Array)
}

/// The key of the first redirect URI that leads off the allowlist. A lone one counts as a list.
fn unpermitted_redirect_uri(sent: Option<&Value>) -> Option<String> {
    let refused = |uri: &Value| uri.as_str().is_some_and(|uri| !is_permitted_redirect_uri(uri));

    match sent? {
        Value::Array(uris) => uris.iter().position(refused).map(|index| index.to_string()),
        Value::Object(uris) => uris.iter().find(|(_, uri)| refused(uri)).map(|(key, _)| key.clone()),
        uri => refused(uri).then(|| "0".to_owned()),
    }
}

/// What the metadata breaks first, its redirect URIs before the rest.
fn refusal(input: &ApiInput) -> Option<Response> {
    let name = [Rule::Nullable, Rule::String, Rule::Min(1), Rule::Max(255)];
    let web_page = |value: &Value| {
        let valid = value
            .as_str()
            .is_some_and(|url| is_url(url) && url.to_ascii_lowercase().starts_with("http"));
        (!valid).then(|| "The :attribute field must be a valid URL.".to_owned())
    };
    let page = [Rule::Nullable, Rule::String, Rule::Check(&web_page), Rule::Max(2048)];
    let redirect_uri = |value: &Value| {
        is_allowed_redirect_uri(value.as_str().unwrap_or_default())
            .err()
            .map(|reason| format!(":attribute {reason}"))
    };

    let mut validator = Validator::new(input);
    validator
        .field("client_name", &name)
        .field("name", &name)
        .field(
            "redirect_uris",
            &[Rule::Required, Rule::Array, Rule::Min(1), Rule::Max(10)],
        )
        .field("logo_uri", &page)
        .field("client_uri", &page)
        .items(
            "redirect_uris",
            &[
                Rule::Bail,
                Rule::Required,
                Rule::String,
                Rule::Max(1024),
                Rule::Check(&redirect_uri),
            ],
        );

    let (error, reason) = match validator.first_error("redirect_uris") {
        Some(reason) => ("invalid_redirect_uri", reason),
        None => ("invalid_client_metadata", validator.first_error("")?),
    };

    Some(refused(error, reason))
}

fn refused(error: &str, reason: &str) -> Response {
    answer(
        StatusCode::BAD_REQUEST,
        json!({ "error": error, "error_description": reason }),
    )
}

fn answer(status: StatusCode, body: Value) -> Response {
    (status, Json(body)).into_response()
}
