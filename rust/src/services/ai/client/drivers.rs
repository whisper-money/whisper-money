//! What tells one laravel/ai driver from another: where a prompt is posted, how its body is written,
//! how an error body and an answer are read, and which failed status means a bad key.

use serde_json::{Value, json};

use super::{AiError, Prompt, usage};
use crate::config::ai::AiProviders;
use crate::support::json_encoding::{self, Flags};

/// The drivers this client speaks, by the provider name laravel/ai's default config gives them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Driver {
    /// `GeminiGateway`: the Interactions API.
    Gemini,
    /// `OllamaGateway`: `/api/chat`, the schema both in the system message and as `format`.
    Ollama,
    /// `OpenAiCompatibleGateway`: Chat Completions with a `json_schema` response format.
    OpenAiCompatible,
}

/// A prompt ready to post.
pub(super) struct Outbound {
    pub url: String,
    /// `(name, value)`: the key, when one is configured.
    pub auth: Option<(&'static str, String)>,
    pub body: String,
}

impl Driver {
    /// The driver behind a provider name. laravel/ai looks the name up in `ai.providers` and reads
    /// its `driver`; the app's config only has the three default providers, each named after its
    /// driver, so the name is the driver here.
    pub fn named(provider: &str) -> Option<Self> {
        match provider {
            "gemini" => Some(Self::Gemini),
            "ollama" => Some(Self::Ollama),
            "openai-compatible" => Some(Self::OpenAiCompatible),
            _ => None,
        }
    }

    /// The request `prompt` is sent as.
    ///
    /// # Errors
    ///
    /// An OpenAI-compatible endpoint without a URL fails before anything is sent, as
    /// `CreatesOpenAiCompatibleClient::baseUrl()` does.
    pub fn outbound(self, prompt: &Prompt<'_>) -> Result<Outbound, AiError> {
        let app_config = laravel::config();
        let config = app_config.section::<AiProviders>();
        // `filled()`: a key of only spaces sends no header.
        let bearer = |key: &Option<String>| {
            key.as_deref()
                .filter(|key| !key.trim().is_empty())
                .map(|key| ("Authorization", format!("Bearer {key}")))
        };

        Ok(match self {
            Self::Gemini => Outbound {
                url: endpoint(&config.gemini_url, "interactions"),
                auth: config
                    .gemini_key
                    .clone()
                    .filter(|key| !key.is_empty())
                    .map(|key| ("x-goog-api-key", key)),
                body: json_encoding::encode(&gemini_body(prompt)),
            },
            Self::Ollama => Outbound {
                url: endpoint(&config.ollama_url, "api/chat"),
                auth: bearer(&config.ollama_key),
                body: json_encoding::encode(&ollama_body(prompt)),
            },
            Self::OpenAiCompatible => {
                let url = config
                    .openai_compatible_url
                    .as_deref()
                    .filter(|url| !url.trim().is_empty())
                    .ok_or_else(|| {
                        AiError::InvalidArgument(format!(
                            "The [{}] openai-compatible provider requires a 'url' to be configured.",
                            prompt.provider
                        ))
                    })?;
                Outbound {
                    url: endpoint(url, "chat/completions"),
                    auth: bearer(&config.openai_compatible_key),
                    body: json_encoding::encode_with(
                        &openai_compatible_body(prompt),
                        Flags {
                            unescaped_slashes: true,
                            ..Flags::default()
                        },
                    ),
                }
            }
        })
    }

    /// `HandlesFailoverErrors::isInvalidApiKey()`, as each gateway has it.
    pub fn is_invalid_api_key(self, status: u16, body: &Value) -> bool {
        match self {
            Self::Gemini => gemini_invalid_api_key(status, gemini_error(body)),
            Self::Ollama | Self::OpenAiCompatible => status == 401,
        }
    }

    /// `ParsesTextResponses::validateTextResponse()`.
    ///
    /// # Errors
    ///
    /// An error body, or (Gemini) an interaction that failed for any reason but a safety block.
    pub fn validate(self, data: &Value) -> Result<(), AiError> {
        if is_empty(data) || !data["error"].is_null() {
            return Err(AiError::Response(match self {
                Self::Gemini => format!(
                    "Gemini Error: [{}] {}",
                    scalar_or(&data["error"]["code"], "unknown"),
                    data["error"]["message"].as_str().unwrap_or("Unknown Gemini error."),
                ),
                Self::Ollama => format!("Ollama Error: {}", scalar_or(&data["error"], "Unknown Ollama error.")),
                Self::OpenAiCompatible => format!(
                    "OpenAI-compatible Error: [{}] {}",
                    scalar_or(&data["error"]["type"], "unknown"),
                    scalar_or(&data["error"]["message"], "Unknown error."),
                ),
            }));
        }

        match self {
            Self::Gemini => gemini_interaction_completed(data),
            Self::Ollama | Self::OpenAiCompatible => Ok(()),
        }
    }

    /// `extractText()`: the model's answer.
    pub fn text(self, data: &Value) -> String {
        match self {
            Self::Gemini => gemini_output(data),
            Self::Ollama => text_of(&data["message"]["content"]),
            Self::OpenAiCompatible => text_of(&data["choices"][0]["message"]["content"]),
        }
    }

    /// `extractUsage()`: the input and output tokens the answer reports. Gemini bills its thinking
    /// tokens with the output.
    pub fn usage(self, data: &Value) -> (i64, i64) {
        match self {
            Self::Gemini => {
                let usage = &data["usage"];
                (
                    usage::count(usage, "total_input_tokens"),
                    usage::count(usage, "total_output_tokens") + usage::count(usage, "total_thought_tokens"),
                )
            }
            Self::Ollama => (
                usage::count(data, "prompt_eval_count"),
                usage::count(data, "eval_count"),
            ),
            Self::OpenAiCompatible => {
                let usage = &data["usage"];
                (
                    usage::count(usage, "prompt_tokens"),
                    usage::count(usage, "completion_tokens"),
                )
            }
        }
    }
}

/// Gemini's `BuildsTextRequests::assembleRequestBody()` for a single user message and no tools.
fn gemini_body(prompt: &Prompt<'_>) -> Value {
    let mut body = json!({
        "model": prompt.model,
        // Gemini rejects a text block without text, so an empty message sends none.
        "input": [{ "type": "user_input", "content": if is_blank(prompt.text) {
            json!([])
        } else {
            json!([{ "type": "text", "text": prompt.text }])
        } }],
        "store": false,
    });
    if !is_blank(prompt.instructions) {
        body["system_instruction"] = json!(prompt.instructions);
    }
    if let Some(schema) = prompt.schema {
        body["response_format"] = json!({ "type": "text", "mime_type": "application/json", "schema": schema });
    }

    body
}

/// Ollama's `buildChatRequestBody()`: the schema rides in the system message too
/// (`composeInstructions()`), since a local model may not honour `format` alone.
fn ollama_body(prompt: &Prompt<'_>) -> Value {
    let system = match prompt.schema {
        Some(schema) => {
            let schema = json_encoding::encode_with(
                schema,
                Flags {
                    unescaped_unicode: true,
                    pretty_print: true,
                    ..Flags::default()
                },
            );
            let rule = format!(
                "You MUST respond EXCLUSIVELY with a JSON object that strictly adheres to the following schema. Do NOT explain or add other content. Validate your response against this schema:\n{schema}"
            );
            if is_blank(prompt.instructions) {
                rule
            } else {
                format!("{}\n\n{rule}", prompt.instructions)
            }
        }
        None => prompt.instructions.to_owned(),
    };
    let mut body = json!({
        "model": prompt.model,
        "messages": chat_messages(&system, prompt.text),
        "stream": false,
    });
    if let Some(schema) = prompt.schema {
        body["format"] = schema.clone();
    }

    body
}

/// The OpenAI-compatible `buildStepBody()`: no agent here is `#[Strict]`.
fn openai_compatible_body(prompt: &Prompt<'_>) -> Value {
    let mut body = json!({
        "model": prompt.model,
        "messages": chat_messages(prompt.instructions, prompt.text),
    });
    if let Some(schema) = prompt.schema {
        body["response_format"] = json!({
            "type": "json_schema",
            "json_schema": { "name": "schema_definition", "schema": schema, "strict": false },
        });
    }

    body
}

/// A path under a provider's base URL, which may or may not end in a slash.
fn endpoint(base: &str, path: &str) -> String {
    format!("{}/{path}", base.trim_end_matches('/'))
}

/// `mapMessagesToChat()`: the system message when there is one, then the user's.
fn chat_messages(system: &str, text: &str) -> Value {
    let mut messages = Vec::new();
    if !is_blank(system) {
        messages.push(json!({ "role": "system", "content": system }));
    }
    messages.push(json!({ "role": "user", "content": text }));

    Value::Array(messages)
}

/// PHP's `blank()` of a string.
fn is_blank(text: &str) -> bool {
    text.trim().is_empty()
}

/// PHP's `! $data`, for a decoded body.
fn is_empty(data: &Value) -> bool {
    match data {
        Value::Null => true,
        Value::Object(map) => map.is_empty(),
        Value::Array(items) => items.is_empty(),
        _ => false,
    }
}

/// A value as `sprintf('%s')` writes it, or `fallback` where PHP's `??` would take it.
fn scalar_or(value: &Value, fallback: &str) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Number(number) => number.to_string(),
        Value::Bool(true) => "1".to_owned(),
        Value::Bool(false) => String::new(),
        _ => fallback.to_owned(),
    }
}

/// `$message['content'] ?? ''`.
fn text_of(content: &Value) -> String {
    match content {
        Value::Null => String::new(),
        other => scalar_or(other, ""),
    }
}

/// The Interactions API wraps its error body in a list.
fn gemini_error(body: &Value) -> &Value {
    let wrapped = &body[0]["error"];
    if wrapped.is_null() { &body["error"] } else { wrapped }
}

/// `HandlesGeminiErrors::isInvalidApiKey()`.
fn gemini_invalid_api_key(status: u16, error: &Value) -> bool {
    let message = error["message"].as_str().unwrap_or_default();
    match status {
        401 => true,
        400 => error["details"]
            .as_array()
            .is_some_and(|details| details.iter().any(|detail| detail["reason"] == "API_KEY_INVALID")),
        403 => message.contains("unregistered callers") || message.contains("reported as leaked"),
        _ => false,
    }
}

/// An interaction failed or cancelled for any reason but a safety block (which answers with no text
/// instead) is an error.
fn gemini_interaction_completed(data: &Value) -> Result<(), AiError> {
    let errors = data["errors"].as_array().map(Vec::as_slice).unwrap_or_default();
    let status = data["status"].as_str().unwrap_or_default();
    if matches!(status, "failed" | "cancelled") && !gemini_was_blocked(errors) {
        let first = errors.first().unwrap_or(&Value::Null);
        return Err(AiError::Response(format!(
            "Gemini Error: [{}] {}",
            scalar_or(&first["code"], status),
            first["message"]
                .as_str()
                .unwrap_or("The Gemini interaction did not complete."),
        )));
    }

    Ok(())
}

fn gemini_was_blocked(errors: &[Value]) -> bool {
    errors.iter().any(|error| {
        let haystack = format!(
            "{} {}",
            scalar_or(&error["code"], ""),
            error["message"].as_str().unwrap_or_default()
        )
        .to_lowercase();
        ["safety", "blocked", "blocklist", "prohibited", "recitation"]
            .iter()
            .any(|word| haystack.contains(word))
    })
}

/// `extractText()`: the text blocks of every `model_output` step, in order.
fn gemini_output(data: &Value) -> String {
    let steps = data["steps"].as_array().map(Vec::as_slice).unwrap_or_default();
    steps
        .iter()
        .filter(|step| step["type"] == "model_output")
        .flat_map(|step| {
            let blocks = if step["summary"].is_null() {
                &step["content"]
            } else {
                &step["summary"]
            };
            blocks.as_array().cloned().unwrap_or_default()
        })
        .filter_map(|block| block["text"].as_str().map(str::to_owned))
        .collect()
}
