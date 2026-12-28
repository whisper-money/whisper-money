//! A JSON-RPC message as laravel/mcp reads it (`JsonRpcRequest`, `JsonRpcNotification`,
//! `JsonRpcException`), refusals word for word.

use laravel::http::StatusCode;
use serde_json::{Map, Value, json};

use crate::support::loose_casts;

pub const INVALID_REQUEST: i64 = -32600;
pub const METHOD_NOT_FOUND: i64 = -32601;
pub const INVALID_PARAMS: i64 = -32602;
pub const INTERNAL_ERROR: i64 = -32603;
pub const PARSE_ERROR: i64 = -32700;
pub const HEADER_MISMATCH: i64 = -32020;
pub const UNSUPPORTED_PROTOCOL_VERSION: i64 = -32022;

pub const PROTOCOL_VERSION: &str = "io.modelcontextprotocol/protocolVersion";
const CLIENT_CAPABILITIES: &str = "io.modelcontextprotocol/clientCapabilities";

/// The versions a message names in its `_meta`.
pub const SUPPORTED_VERSIONS: [&str; 1] = ["2026-07-28"];
/// The versions a client agrees on with `initialize`, the preferred one first.
pub const HANDSHAKE_VERSIONS: [&str; 3] = ["2025-11-25", "2025-06-18", "2025-03-26"];

pub enum Message {
    Notification,
    Call(Call),
}

/// A request that expects an answer.
pub struct Call {
    pub id: Value,
    pub method: String,
    pub params: Map<String, Value>,
}

/// A refusal, sent as the message's `error`.
#[derive(Debug)]
pub struct RpcError {
    code: i64,
    pub body: Value,
}

/// Reads a message, or says why it is no JSON-RPC.
///
/// # Errors
///
/// Fails with the refusal to answer.
pub fn parse(raw: &[u8]) -> Result<Message, RpcError> {
    let anonymous = |code, message: &str| RpcError::new(None, code, message);
    let message =
        decode(raw).ok_or_else(|| anonymous(PARSE_ERROR, "Parse error: Invalid JSON was received by the server."))?;
    let mut message = as_object(message)
        .ok_or_else(|| anonymous(INVALID_REQUEST, "Invalid Request: The request must be a JSON object."))?;
    let is_versioned = message.get("jsonrpc").is_some_and(|version| version == "2.0");
    let method = message.get("method").and_then(Value::as_str).map(str::to_owned);
    let params = message
        .shift_remove("params")
        .map_or_else(|| Some(Map::new()), as_object);
    let invalid_params = "Invalid params: The [params] member must be an object.";

    let Some(id) = message.shift_remove("id") else {
        return if !is_versioned {
            Err(anonymous(
                INVALID_REQUEST,
                "Invalid Request: Invalid JSON-RPC version. Must be \"2.0\".",
            ))
        } else if method.is_none() {
            Err(anonymous(
                INVALID_REQUEST,
                "Invalid Request: Invalid or missing \"method\". Must be a string.",
            ))
        } else if params.is_none() {
            Err(anonymous(INVALID_PARAMS, invalid_params))
        } else {
            Ok(Message::Notification)
        };
    };

    if !id.is_string() && !id.is_i64() {
        return Err(anonymous(
            INVALID_REQUEST,
            "Invalid Request: The [id] member must be a string, number.",
        ));
    }
    let refused = |code, message: &str| RpcError::new(Some(id.clone()), code, message);
    if !is_versioned {
        return Err(refused(
            INVALID_REQUEST,
            "Invalid Request: The [jsonrpc] member must be exactly [2.0].",
        ));
    }
    let method = method.ok_or_else(|| {
        refused(
            INVALID_REQUEST,
            "Invalid Request: The [method] member is required and must be a string.",
        )
    })?;
    let params = params.ok_or_else(|| refused(INVALID_PARAMS, invalid_params))?;

    Ok(Message::Call(Call { id, method, params }))
}

/// `json_decode($raw, true)`, where an empty object is a list too.
#[must_use]
pub fn decode(raw: &[u8]) -> Option<Value> {
    serde_json::from_slice(raw)
        .ok()
        .map(|value| loose_casts::as_decoded_array(&value))
}

/// The fields of a decoded object. An empty one reads as `[]`.
fn as_object(value: Value) -> Option<Map<String, Value>> {
    match value {
        Value::Object(fields) => Some(fields),
        Value::Array(items) if items.is_empty() => Some(Map::new()),
        _ => None,
    }
}

/// The version `initialize` settles on: the one asked for, or else the latest.
#[must_use]
pub fn handshake_version(asked: Option<&Value>) -> &'static str {
    HANDSHAKE_VERSIONS
        .into_iter()
        .find(|version| asked.is_some_and(|asked| asked == version))
        .unwrap_or(HANDSHAKE_VERSIONS[0])
}

impl Call {
    /// The message's `_meta`, or nothing when it is no object.
    #[must_use]
    pub fn meta(&self) -> Option<&Map<String, Value>> {
        self.params.get("_meta").and_then(Value::as_object)
    }

    /// Whether the message is of a version before 2026-07-28, which its `_meta` doesn't name.
    #[must_use]
    pub fn is_legacy(&self) -> bool {
        self.meta()
            .is_none_or(|meta| !meta.contains_key(PROTOCOL_VERSION) && !meta.contains_key(CLIENT_CAPABILITIES))
    }

    /// Refuses a message that isn't legacy unless its `_meta` is whole and of a version served.
    ///
    /// # Errors
    ///
    /// Fails with the refusal to answer.
    pub fn supported(&self) -> Result<(), RpcError> {
        if self.is_legacy() {
            return Ok(());
        }

        let member = |name: &str| self.meta().and_then(|meta| meta.get(name));
        let missing = |name: &str| {
            self.error(
                INVALID_PARAMS,
                format!("Invalid params: The request [_meta] is missing the required [{name}] member."),
            )
        };
        let version = member(PROTOCOL_VERSION)
            .and_then(Value::as_str)
            .ok_or_else(|| missing(PROTOCOL_VERSION))?;
        member(CLIENT_CAPABILITIES)
            .cloned()
            .and_then(as_object)
            .ok_or_else(|| missing(CLIENT_CAPABILITIES))?;
        if !SUPPORTED_VERSIONS.contains(&version) {
            return Err(self
                .error(UNSUPPORTED_PROTOCOL_VERSION, "Unsupported protocol version")
                .with_data(json!({ "supported": SUPPORTED_VERSIONS, "requested": version })));
        }

        Ok(())
    }

    /// The `arguments` of the call, empty when it has none.
    ///
    /// # Errors
    ///
    /// Fails with the refusal to answer when they are no object.
    pub fn arguments(&self) -> Result<Map<String, Value>, RpcError> {
        match self.params.get("arguments") {
            None => Ok(Map::new()),
            Some(arguments) => as_object(arguments.clone()).ok_or_else(|| {
                self.error(
                    INVALID_PARAMS,
                    "Invalid params: The [arguments] member must be an object.",
                )
            }),
        }
    }

    /// The parameter that names what the method acts on, which the `Mcp-Name` header repeats.
    #[must_use]
    pub fn name_key(&self) -> Option<&'static str> {
        match self.method.as_str() {
            "tools/call" | "prompts/get" => Some("name"),
            "resources/read" => Some("uri"),
            _ => None,
        }
    }

    #[must_use]
    pub fn error(&self, code: i64, message: impl Into<String>) -> RpcError {
        RpcError::new(Some(self.id.clone()), code, message)
    }
}

impl RpcError {
    #[must_use]
    pub fn new(id: Option<Value>, code: i64, message: impl Into<String>) -> Self {
        let error = json!({ "code": code, "message": message.into() });
        let body = match id {
            Some(id) => json!({ "jsonrpc": "2.0", "id": id, "error": error }),
            None => json!({ "jsonrpc": "2.0", "error": error }),
        };

        Self { code, body }
    }

    #[must_use]
    pub fn with_data(mut self, data: Value) -> Self {
        self.body["error"]["data"] = data;
        self
    }

    /// The HTTP status the refusal is sent with.
    #[must_use]
    pub fn status(&self) -> StatusCode {
        match self.code {
            METHOD_NOT_FOUND => StatusCode::NOT_FOUND,
            INTERNAL_ERROR => StatusCode::INTERNAL_SERVER_ERROR,
            _ => StatusCode::BAD_REQUEST,
        }
    }
}
