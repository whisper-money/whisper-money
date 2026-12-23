//! What every tool shares: `App\Mcp\Tools\McpTool`.

use std::future::poll_fn;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::pin::{Pin, pin};
use std::task::Poll;

use indexmap::IndexSet;
use laravel::model::create;
use laravel::str::Uuid;
use laravel::validation::InvalidInput;
use serde_json::{Map, Value, json};

use crate::config::accounts::Accounts;
use crate::enums::PlanFeature;
use crate::http::handlers::api_v1::input::{ApiInput, php_string};
use crate::http::handlers::api_v1::{Owned, id_values, sent_ids};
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
    /// The arguments a call can't leave out.
    pub required: &'static [&'static str],
    /// Neither listed nor callable without the `Forecast` flag (`shouldRegister`).
    pub needs_forecast: bool,
    pub respond: fn(ToolCall) -> Answer,
}

/// What a tool that only reads leaves unsaid: `Tool { …, ..READ }`.
pub const READ: Tool = Tool {
    name: "",
    description: "",
    read_only: true,
    arguments: || json!({}),
    required: &[],
    needs_forecast: false,
    respond: |_| Box::pin(async { Err(laravel::Error::msg("The tool has no answer.")) }),
};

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
        let mut schema = json!({ "type": "object", "properties": (self.arguments)() });
        if !self.required.is_empty() {
            schema["required"] = json!(self.required);
        }

        json!({
            "name": self.name,
            "title": title,
            "description": self.description,
            "inputSchema": schema,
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

    /// Runs the tool. What it refuses, or fails at (a panic too), is an answer the assistant reads,
    /// not a protocol error.
    pub async fn call(&self, user: &User, arguments: Map<String, Value>) -> Value {
        let (text, is_error) = match caught(self.run(user, arguments)).await {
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

/// The outcome of `running`, with a panic as an error: PHP's server catches any `Throwable`, a broken
/// assertion of a service included.
async fn caught<T>(running: impl Future<Output = laravel::Result<T>>) -> laravel::Result<T> {
    let mut running = pin!(running);

    poll_fn(
        |context| match catch_unwind(AssertUnwindSafe(|| running.as_mut().poll(context))) {
            Ok(polled) => polled,
            Err(panicked) => {
                let message = panicked
                    .downcast_ref::<String>()
                    .map(String::as_str)
                    .or_else(|| panicked.downcast_ref::<&str>().copied())
                    .unwrap_or("no message");

                Poll::Ready(Err(laravel::Error::msg(format!("A tool panicked: {message}"))))
            }
        },
    )
    .await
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
    /// `$request->string()` of a list is an error of PHP's, not text.
    ///
    /// # Errors
    ///
    /// Fails when one of the fields holds a list.
    pub fn refuse_lists(&self, fields: &[&str]) -> laravel::Result<()> {
        for field in fields {
            if matches!(self.arguments.get(field), Some(Value::Array(_) | Value::Object(_))) {
                return Err(laravel::Error::msg(format!("The `{field}` argument is no text.")));
            }
        }

        Ok(())
    }

    /// `(array) $value`, each item as text: none for a field that is missing or null.
    ///
    /// # Errors
    ///
    /// Fails when an item is a list itself.
    pub fn texts(&self, field: &str) -> laravel::Result<Vec<String>> {
        let items = id_values(self.arguments.get(field).filter(|value| !value.is_null()));
        if items.iter().any(|item| item.is_array() || item.is_object()) {
            return Err(laravel::Error::msg(format!("An id in `{field}` is no text.")));
        }

        Ok(items.into_iter().map(php_string).collect())
    }

    /// `ownRowsInSpace`: the ids sent in `field`, all of which must name the caller's own live rows
    /// of this kind in the space.
    ///
    /// # Errors
    ///
    /// Fails with the message for the assistant when one doesn't, or when the rows can't be read.
    pub async fn own_ids(&self, space: &Space, field: &str, kind: Owned) -> laravel::Result<Vec<Uuid>> {
        let ids: IndexSet<String> = self
            .texts(field)?
            .into_iter()
            .filter(|id| !matches!(id.as_str(), "" | "0"))
            .collect();

        let sent = json!(ids);
        if kind.found(&self.user, space, Some(&sent)).await?.len() != ids.len() {
            let (singular, plural) = kind.names();
            let message = format!(
                "One or more {singular} ids are not {plural} of yours in space {}. Call list_{plural} to see valid ids.",
                space.id
            );
            let mut invalid = InvalidInput::new();
            invalid.add(field.to_owned(), message);

            return Err(invalid.into());
        }

        Ok(sent_ids(Some(&sent)))
    }

    /// The space the tool works on: its `space` argument, or the user's personal one.
    ///
    /// # Errors
    ///
    /// Fails with the message for the assistant when the user can't reach the space.
    pub async fn space(&mut self) -> laravel::Result<Space> {
        self.refuse_lists(&["space"])?;

        space_resolver::resolve(
            &mut self.user,
            &self.arguments.space(),
            "Call list_spaces to see valid ids.",
        )
        .await
    }
}
