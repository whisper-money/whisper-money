//! `OpenApiController`: the public API's OpenAPI spec, public and cacheable.

use laravel::http::HeaderValue;
use laravel::prelude::*;

/// The spec Scramble generates for the PHP app, encoded as `OpenApiController` encodes it, with
/// the app URL left as `{{APP_URL}}`. `tests/Feature/Api/V1/OpenApiRustSpecTest.php` keeps it in
/// step with PHP and regenerates it.
const SPEC: &str = include_str!("../../../../resources/api/openapi.json");

const APP_URL: &str = "{{APP_URL}}";

/// The spec, with the server and OAuth URLs on the app's own address, cacheable for an hour.
// @parity route:GET /api/v1/openapi.json
pub async fn show() -> laravel::Result<Response> {
    let app_url = crate::http::app_url("").await?;
    let spec = SPEC.replace(APP_URL, &json_string_content(&app_url)?);

    Ok(spec
        .into_response()
        .with_header("content-type", HeaderValue::from_static("application/json"))
        .with_header("cache-control", HeaderValue::from_static("max-age=3600, public")))
}

/// The text as it stands between the quotes of a JSON string. `json_encode` would also write any
/// non-ASCII character as `\uXXXX`, where this keeps it raw: the same string, and an app URL is
/// ASCII.
fn json_string_content(text: &str) -> laravel::Result<String> {
    let quoted = serde_json::to_string(text)?;

    Ok(quoted[1..quoted.len() - 1].to_owned())
}
