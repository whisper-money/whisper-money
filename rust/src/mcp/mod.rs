//! The MCP server AI assistants connect to: `App\Mcp\Servers\WhisperMoneyServer` and the part of
//! laravel/mcp it runs on, over streamable HTTP. A message is a JSON-RPC request answered on its
//! own; the server keeps no session between two of them.
//!
//! Two protocol generations are served at once. A message whose `_meta` names its protocol version
//! follows 2026-07-28; one that doesn't is [legacy](message::Call::is_legacy), and starts with
//! `initialize`.

pub mod header_value;
pub mod message;
mod pagination;
mod resources;
pub mod tool;
pub mod tools;

use laravel::http::StatusCode;
use serde_json::{Map, Value, json};

use crate::http::handlers::api_v1::input::{ApiInput, Rule, Validator};
use crate::models::User;
use crate::services::forecast::audience;
use crate::support::json_encoding::{self, Flags};
use message::{Call, INTERNAL_ERROR, INVALID_PARAMS, METHOD_NOT_FOUND, Message, RpcError};
use tool::Tool;

const INSTRUCTIONS: &str = include_str!("../../resources/mcp/instructions.md");
const SUBSCRIPTION_ID: &str = "io.modelcontextprotocol/subscriptionId";
const SERVER_INFO: &str = "io.modelcontextprotocol/serverInfo";

/// The methods whose answer a client may cache, which say for how long.
const CACHEABLE_METHODS: [&str; 6] = [
    "server/discover",
    "tools/list",
    "prompts/list",
    "resources/list",
    "resources/templates/list",
    "resources/read",
];

const OTHER_METHODS: [&str; 5] = ["initialize", "ping", "tools/call", "prompts/get", "completion/complete"];

/// What the endpoint answers a message with.
#[derive(Debug)]
pub enum Reply {
    /// A notification, which has no answer.
    Accepted,
    Json(StatusCode, String),
    /// Messages sent as server-sent events.
    Stream(String),
}

/// Whose assistant is calling.
pub struct Caller {
    pub user: User,
    /// Whether it may change anything: an assistant the user signed in always, a personal access
    /// token when it carries `mcp:write`.
    pub can_write: bool,
    /// The URL it called.
    pub url: String,
}

/// Answers a message sent by `caller`'s assistant.
pub async fn answer(raw: &[u8], caller: &Caller) -> Reply {
    let call = match message::parse(raw) {
        Ok(Message::Notification) => return Reply::Accepted,
        Ok(Message::Call(call)) => call,
        Err(error) => return refused(&error),
    };
    if call.method == "subscriptions/listen" && call.supported().is_ok() {
        return match call.arguments() {
            Ok(_) => listen(&call),
            Err(error) => refused(&error),
        };
    }

    match result(&call, caller).await {
        Ok(result) => Reply::Json(StatusCode::OK, encode(&envelope(&call, result))),
        Err(error) => refused(&error),
    }
}

async fn result(call: &Call, caller: &Caller) -> Result<Value, RpcError> {
    call.supported()?;
    let not_found = || call.error(METHOD_NOT_FOUND, format!("The method [{}] was not found.", call.method));
    if !call.is_legacy() && matches!(call.method.as_str(), "initialize" | "ping") {
        return Err(not_found());
    }

    let method = call.method.as_str();
    if !CACHEABLE_METHODS.contains(&method) && !OTHER_METHODS.contains(&method) {
        return Err(not_found());
    }
    let arguments = call.arguments()?;

    match method {
        "initialize" => Ok(json!({
            "protocolVersion": message::handshake_version(call.params.get("protocolVersion")),
            "capabilities": capabilities(),
            "serverInfo": server_info(),
            "instructions": INSTRUCTIONS.trim_end(),
        })),
        "server/discover" => Ok(json!({
            "supportedVersions": message::SUPPORTED_VERSIONS,
            "capabilities": capabilities(),
            "instructions": INSTRUCTIONS.trim_end(),
        })),
        "tools/list" => {
            let forecasts = forecasts(call, &caller.user).await?;
            let tools = tools::ALL
                .iter()
                .filter(|tool| forecasts || !tool.needs_forecast)
                .map(|tool| tool.definition())
                .collect();

            pagination::page(call, "tools", tools)
        }
        "tools/call" => Ok(tool_named(call, &caller.user).await?.call(caller, arguments).await),
        "resources/list" => pagination::page(call, "resources", vec![resources::definition(caller)]),
        "resources/templates/list" => pagination::page(call, "resourceTemplates", Vec::new()),
        "resources/read" => resources::read(call, caller),
        "prompts/list" => pagination::page(call, "prompts", Vec::new()),
        "prompts/get" => Err(unknown_prompt(call)?),
        "completion/complete" => Err(call.error(METHOD_NOT_FOUND, "Server does not support completions capability.")),
        "ping" => Ok(json!({})),
        _ => Err(not_found()),
    }
}

fn capabilities() -> Value {
    json!({
        "tools": { "listChanged": false },
        "resources": { "listChanged": false },
        "prompts": { "listChanged": false },
        "extensions": { "io.modelcontextprotocol/ui": {} },
    })
}

fn server_info() -> Value {
    json!({ "name": "Whisper Money", "version": "1.0.0" })
}

async fn tool_named(call: &Call, user: &User) -> Result<&'static Tool, RpcError> {
    let name = text_param(call, "name")?.ok_or_else(|| call.error(INVALID_PARAMS, "Missing [name] parameter."))?;
    let tool = tools::ALL.iter().copied().find(|tool| tool.name == name);

    match tool {
        Some(tool) if !tool.needs_forecast || forecasts(call, user).await? => Ok(tool),
        _ => Err(call.error(INVALID_PARAMS, format!("Tool [{name}] not found."))),
    }
}

/// Whether the user has the forecast.
async fn forecasts(call: &Call, user: &User) -> Result<bool, RpcError> {
    audience::is_active(user).await.map_err(|error| {
        laravel::report(error);

        call.error(INTERNAL_ERROR, "Something went wrong while processing the request.")
    })
}

/// The server has no prompts.
fn unknown_prompt(call: &Call) -> Result<RpcError, RpcError> {
    let name = text_param(call, "name")?.unwrap_or_default();

    Ok(if is_falsy(name) {
        call.error(INVALID_PARAMS, "Missing [name] parameter.")
    } else {
        call.error(INVALID_PARAMS, format!("Prompt [{name}] not found."))
    })
}

fn is_falsy(text: &str) -> bool {
    text.is_empty() || text == "0"
}

/// A parameter validated as `['nullable', 'string']`.
fn text_param<'a>(call: &'a Call, name: &'static str) -> Result<Option<&'a str>, RpcError> {
    validate(call, |validator| {
        validator.field(name, &[Rule::Nullable, Rule::String]);
    })?;

    Ok(call.params.get(name).and_then(Value::as_str))
}

/// Checks the parameters of `call`, whose messages laravel/mcp joins in one.
fn validate(call: &Call, rules: impl FnOnce(&mut Validator<'_>)) -> Result<(), RpcError> {
    let input = ApiInput::from_fields(call.params.clone());
    let mut validator = Validator::new(&input);
    rules(&mut validator);

    validator.finish().map_err(|error| {
        call.error(
            INVALID_PARAMS,
            tool::validation_messages(&error).unwrap_or_else(|| "The given data was invalid.".to_owned()),
        )
    })
}

/// `subscriptions/listen`: the server never notifies anything, so the stream is acknowledged and
/// closed.
fn listen(call: &Call) -> Reply {
    let meta = json!({ SUBSCRIPTION_ID: call.id });
    let acknowledged = json!({
        "jsonrpc": "2.0",
        "method": "notifications/subscriptions/acknowledged",
        "params": { "_meta": meta, "notifications": {} },
    });
    let closed = envelope(call, json!({ "_meta": meta }));

    Reply::Stream(
        [acknowledged, closed]
            .iter()
            .map(|message| format!("data: {}\n\n", encode(message)))
            .collect(),
    )
}

/// The answer to a call that worked. Since 2026-07-28 it also says that it is whole, how long to
/// cache it and which server gave it.
fn envelope(call: &Call, result: Value) -> Value {
    if call.is_legacy() {
        return json!({ "jsonrpc": "2.0", "id": call.id, "result": result });
    }

    let mut whole = Map::from_iter([("resultType".to_owned(), json!("complete"))]);
    let sent = |name: &str| call.params.get(name).is_some_and(|value| !value.is_null());
    if CACHEABLE_METHODS.contains(&call.method.as_str()) && !sent("inputResponses") && !sent("requestState") {
        whole.insert("ttlMs".to_owned(), json!(0));
        whole.insert("cacheScope".to_owned(), json!("private"));
    }
    if let Value::Object(result) = result {
        whole.extend(result);
    }
    whole.entry("_meta").or_insert_with(|| json!({}))[SERVER_INFO] = server_info();

    json!({ "jsonrpc": "2.0", "id": call.id, "result": whole })
}

fn refused(error: &RpcError) -> Reply {
    Reply::Json(error.status(), encode(&error.body))
}

/// `json_encode($message, JSON_UNESCAPED_UNICODE)`.
fn encode(message: &Value) -> String {
    json_encoding::encode_with(
        message,
        Flags {
            unescaped_unicode: true,
            ..Flags::default()
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The two figures are constants in `welcome.tsx`: only this keeps them honest as tools change.
    /// A tool behind a feature flag is not public, so the page does not count it yet.
    #[test]
    fn the_landing_page_claims_the_number_of_tools_the_server_exposes() {
        let landing = include_str!("../../../resources/js/pages/welcome.tsx");
        let public: Vec<_> = tools::ALL.iter().filter(|tool| !tool.needs_forecast).collect();
        let reads = public.iter().filter(|tool| tool.effect == tool::Effect::Reads).count();
        let writes = public.len() - reads;

        assert!(landing.contains(&format!("const MCP_READ_TOOL_COUNT = {reads};")));
        assert!(landing.contains(&format!("const MCP_WRITE_TOOL_COUNT = {writes};")));
    }

    /// The limit of `ChatGPT`'s submission form. Put what does not fit in an argument's description
    /// or in `resources/mcp/instructions.md`.
    #[test]
    fn a_tool_description_fits_the_submission_form() {
        let long: Vec<_> = tools::ALL
            .iter()
            .filter(|tool| tool.description.chars().count() > 200)
            .map(|tool| tool.name)
            .collect();

        assert!(long.is_empty(), "descriptions over 200 characters: {long:?}");
    }

    /// A tool behind a feature flag stays out of the submission until everyone has it.
    #[test]
    fn the_chatgpt_submission_lists_every_public_tool_as_it_is_served() {
        let submission: Value =
            serde_json::from_str(include_str!("../../../chatgpt-app-submission.json")).expect("valid JSON");
        let submitted = submission["tools"].as_object().expect("the tools by name");
        let public: Vec<_> = tools::ALL.iter().filter(|tool| !tool.needs_forecast).collect();

        for tool in &public {
            let entry = submitted
                .get(tool.name)
                .unwrap_or_else(|| panic!("chatgpt-app-submission.json has no entry for `{}`", tool.name));
            let served = tool.definition();
            for hint in ["readOnlyHint", "openWorldHint", "destructiveHint"] {
                assert_eq!(
                    entry["annotations"][hint], served["annotations"][hint],
                    "`{hint}` of `{}` in chatgpt-app-submission.json",
                    tool.name
                );
            }
            for reason in ["read_only", "open_world", "destructive"] {
                let text = entry["justifications"][format!("{reason}_justification")].as_str();
                assert!(
                    text.is_some_and(|text| !text.is_empty()),
                    "`{}` lacks its {reason}_justification in chatgpt-app-submission.json",
                    tool.name
                );
            }
        }

        let unserved: Vec<_> = submitted
            .keys()
            .filter(|name| !public.iter().any(|tool| tool.name == name.as_str()))
            .collect();
        assert!(unserved.is_empty(), "submitted but not public: {unserved:?}");
    }
}
