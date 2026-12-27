//! The one resource the server offers: the widget preview, an MCP App chat clients draw after the
//! tools that name it.

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::message::{Call, INVALID_PARAMS, RpcError};
use super::{Caller, php_falsy, text_param};
use crate::services::widgets::preview;

const MIME_TYPE: &str = "text/html;profile=mcp-app";

// @parity mcp:resource:ui://whisper-money/widget-preview
pub fn definition(caller: &Caller) -> Value {
    json!({
        "name": "widget-preview",
        "title": "Widget Preview",
        "description": "A live preview of a dashboard widget, drawn with the user's own data as the dashboard would.",
        "mimeType": MIME_TYPE,
        "uri": preview::URI,
        "_meta": app_meta(caller),
    })
}

pub fn read(call: &Call, caller: &Caller) -> Result<Value, RpcError> {
    let uri = text_param(call, "uri")?.unwrap_or_default();
    if uri == preview::URI {
        return Ok(json!({
            "contents": [{
                "text": preview::page(),
                "uri": uri,
                "mimeType": MIME_TYPE,
                "_meta": app_meta(caller),
            }],
        }));
    }

    let message = if php_falsy(uri) {
        "Missing [uri] parameter.".to_owned()
    } else {
        format!("Resource [{uri}] not found.")
    };
    let error = call.error(INVALID_PARAMS, message);

    Err(if uri.is_empty() {
        error
    } else {
        error.with_data(json!({ "uri": uri }))
    })
}

/// How the client frames the app, on the sandbox domain Claude derives from the server's URL.
fn app_meta(caller: &Caller) -> Value {
    let hash = hex::encode(Sha256::digest(caller.url.as_bytes()));

    json!({ "ui": { "prefersBorder": true, "domain": format!("{}.claudemcpcontent.com", &hash[..32]) } })
}
