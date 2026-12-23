//! What every tool shares: `App\Mcp\Tools\McpTool`.

use std::pin::Pin;

use laravel::model::create;
use laravel::validation::InvalidInput;
use serde_json::{Map, Value, json};

use crate::config::accounts::Accounts;
use crate::enums::PlanFeature;
use crate::http::handlers::api_v1::input::ApiInput;
use crate::models::{McpToolCall, Space, User};
use crate::space_resolver;
use crate::support::php_json;

type Answer = Pin<Box<dyn Future<Output = laravel::Result<Value>> + Send>>;

pub struct Tool {
    pub name: &'static str,
    /// At most 200 characters, the limit of `ChatGPT`'s submission form.
    pub description: &'static str,
    pub read_only: bool,
    /// The JSON Schema of each argument.
    pub arguments: fn() -> Value,
    pub respond: fn(ToolCall) -> Answer,
}

/// A call that got past the gates.
pub struct ToolCall {
    pub user: User,
    pub arguments: ApiInput,
}

impl Tool {
    /// The tool as `tools/list` shows it. A client asks for all three hints.
    #[must_use]
    pub fn definition(&self) -> Value {
        let title = self.title();

        json!({
            "name": self.name,
            "title": title,
            "description": self.description,
            "inputSchema": { "type": "object", "properties": (self.arguments)() },
            "annotations": {
                "title": title,
                "readOnlyHint": self.read_only,
                "destructiveHint": false,
                "openWorldHint": false,
            },
        })
    }

    /// `list_spaces` as `List Spaces`.
    pub(super) fn title(&self) -> String {
        self.name
            .split('_')
            .map(|word| {
                let (first, rest) = word.split_at(1);

                first.to_uppercase() + rest
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// Runs the tool. What it refuses, or fails at, is an answer the assistant reads, not a
    /// protocol error.
    pub async fn call(&self, user: &User, arguments: Map<String, Value>) -> Value {
        let (text, is_error) = match self.run(user, arguments).await {
            Ok(Ok(answer)) => (php_json::encode_unescaped(&answer), false),
            Ok(Err(refusal)) => (refusal, true),
            Err(error) => (failure(error), true),
        };

        json!({ "content": [{ "type": "text", "text": text }], "isError": is_error })
    }

    async fn run(&self, user: &User, arguments: Map<String, Value>) -> laravel::Result<Result<Value, String>> {
        if let Some(refusal) = refusal(user).await? {
            return Ok(Err(refusal));
        }

        let call = ToolCall {
            user: user.clone(),
            arguments: ApiInput::from_fields(arguments),
        };
        let answer = (self.respond)(call).await?;
        // The usage metric (`stats:mcp-usage`), which never breaks a call that worked.
        if let Err(error) = create!(McpToolCall {
            user_id: user.id,
            tool: self.name,
        })
        .await
        {
            laravel::report(error);
        }

        Ok(Ok(answer))
    }
}

/// Why no tool runs for this user. The demo account's credentials are public and its data shared,
/// so it never drives the server.
async fn refusal(user: &User) -> laravel::Result<Option<String>> {
    if user.is_restricted_demo_account(&Accounts::current().await?) {
        return Ok(Some(
            "The demo account cannot be connected to an AI assistant.".to_owned(),
        ));
    }
    if !user.can_use_feature(PlanFeature::McpAccess).await? {
        return Ok(Some(format!(
            "A paid (Standard) plan is required to use the Whisper Money MCP. Upgrade your account at {}",
            laravel::url::to("/subscribe")
        )));
    }

    Ok(None)
}

/// What the assistant reads of a tool that failed: which arguments are wrong, or nothing of an
/// error of ours, which is reported.
fn failure(error: laravel::Error) -> String {
    validation_messages(&error).unwrap_or_else(|| {
        laravel::report(error);

        "An internal server error occurred.".to_owned()
    })
}

/// Every message of a validation error, in one line.
#[must_use]
pub fn validation_messages(error: &laravel::Error) -> Option<String> {
    let invalid = error.downcast_ref::<InvalidInput>()?;

    Some(
        invalid
            .errors()
            .values()
            .flatten()
            .cloned()
            .collect::<Vec<_>>()
            .join(" "),
    )
}

impl ToolCall {
    /// The space the tool works on: its `space` argument, or the user's personal one.
    ///
    /// # Errors
    ///
    /// Fails with the message for the assistant when the user can't reach the space.
    pub async fn space(&mut self) -> laravel::Result<Space> {
        if matches!(self.arguments.get("space"), Some(Value::Array(_) | Value::Object(_))) {
            return Err(laravel::Error::msg("The `space` argument is no text."));
        }

        space_resolver::resolve(
            &mut self.user,
            &self.arguments.space(),
            "Call list_spaces to see valid ids.",
        )
        .await
    }
}
