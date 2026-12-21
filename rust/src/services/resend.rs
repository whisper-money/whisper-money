//! `App\Services\ResendService`: adds a user to the Resend contacts, through the API the Resend
//! SDK calls, with the errors it raises.

use laravel::http::client::{self, Response};
use serde_json::{Value, json};

use crate::config::services::Resend;
use crate::console::user_setup::json_last_error_msg;
use crate::models::User;

/// The `name` of an error the Resend API answers with, which the SDK raises even without an
/// `error` key.
const ERROR_NAMES: [&str; 21] = [
    "application_error",
    "concurrent_idempotent_requests",
    "daily_quota_exceeded",
    "internal_server_error",
    "invalid_access",
    "invalid_api_key",
    "invalid_attachment",
    "invalid_from_address",
    "invalid_idempotency_key",
    "invalid_idempotent_request",
    "invalid_parameter",
    "invalid_region",
    "method_not_allowed",
    "missing_api_key",
    "missing_required_field",
    "monthly_quota_exceeded",
    "not_found",
    "rate_limit_exceeded",
    "restricted_api_key",
    "security_error",
    "validation_error",
];

/// `createContact()`: the user's email, and their name split at its first space into a first and
/// a last name.
///
/// # Errors
///
/// Fails when Resend can't be reached or refuses the contact, with the message the SDK's exception
/// carries; with [`NotAnArray`] when it answers with a JSON scalar.
pub async fn create_contact(api_key: &str, user: &User) -> laravel::Result<()> {
    let (first_name, last_name) = user.name.split_once(' ').unwrap_or((&user.name, ""));
    let response = client::post(format!("{}contacts", base_url()))
        .token(api_key)
        .user_agent("resend-php/1.19.0")
        .json(json!({
            "email": user.email,
            "first_name": first_name,
            "last_name": last_name,
            "unsubscribed": false,
        }))
        .send()
        .await?;

    match decoded(&response) {
        Ok(Value::Object(_) | Value::Array(_)) => Ok(()),
        Ok(scalar) => Err(NotAnArray(php_type(&scalar)).into()),
        Err(message) => Err(laravel::Error::msg(message)),
    }
}

/// The `TypeError` the SDK hits when the API answers with a JSON scalar: an `Error`, not an
/// `Exception`, so no `catch (\Exception)` stops it.
#[derive(Debug)]
pub struct NotAnArray(&'static str);

impl std::fmt::Display for NotAnArray {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Resend\\Transporters\\HttpTransporter::request(): Return value must be of type array, {} returned",
            self.0
        )
    }
}

impl std::error::Error for NotAnArray {}

/// `BaseUri::toString()`: `RESEND_BASE_URL`, or the API's own host, as a URL ending in a slash.
fn base_url() -> String {
    let base = laravel::config()
        .section::<Resend>()
        .base_url
        .clone()
        .filter(|base| !base.is_empty())
        .unwrap_or_else(|| "api.resend.com".to_owned());
    let base = if base.starts_with("http://") || base.starts_with("https://") {
        base
    } else {
        format!("https://{base}")
    };

    if base.ends_with('/') { base } else { format!("{base}/") }
}

/// `HttpTransporter::request()`: the decoded body, or the message of the exception the SDK throws
/// for it.
fn decoded(response: &Response) -> Result<Value, String> {
    let content_type = response.header("Content-Type").unwrap_or_default();
    let body = response.bytes();
    let json = content_type.contains("application/json");

    if response.status().as_u16() >= 400 && json {
        let error: Value =
            serde_json::from_slice(body).map_err(|error| json_last_error_msg(body, &error).to_owned())?;
        let named = error["name"].as_str().is_some_and(|name| ERROR_NAMES.contains(&name));
        if error.get("error").is_some_and(|error| !error.is_null()) || named {
            return Err(error_message(
                error.get("error").filter(|error| !error.is_null()).unwrap_or(&error),
            ));
        }
    }

    if !json {
        let shown: Vec<u8> = body.iter().copied().take(200).collect();
        return Err(format!(
            "Unexpected Content-Type '{content_type}'. Response body: {}",
            String::from_utf8_lossy(&shown)
        ));
    }
    if String::from_utf8_lossy(body).trim().is_empty() {
        return Err("Empty response body".to_owned());
    }
    serde_json::from_slice(body).map_err(|error| json_last_error_msg(body, &error).to_owned())
}

/// `ErrorException`'s message: the error's `message`, or the error itself when it isn't an array.
fn error_message(error: &Value) -> String {
    let message = match error {
        Value::Object(fields) => fields.get("message"),
        Value::Array(_) => None,
        Value::String(message) => return message.clone(),
        other => return other.to_string(),
    };

    match message {
        None => "Undefined array key \"message\"".to_owned(),
        Some(Value::String(message)) => message.clone(),
        Some(Value::Null | Value::Bool(false)) => String::new(),
        Some(Value::Bool(true)) => "1".to_owned(),
        Some(other) => other.to_string(),
    }
}

fn php_type(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(true) => "true",
        Value::Bool(false) => "false",
        Value::Number(number) if number.is_f64() => "float",
        Value::Number(_) => "int",
        _ => "string",
    }
}
