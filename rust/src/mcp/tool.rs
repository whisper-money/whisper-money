//! What every tool shares: `App\Mcp\Tools\McpTool`.

use std::future::poll_fn;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::pin::{Pin, pin};
use std::task::Poll;

use indexmap::IndexSet;
use laravel::db::Builder;
use laravel::model::{Model, create};
use laravel::str::Uuid;
use laravel::validation::InvalidInput;
use serde_json::{Map, Value, json};

use crate::config::accounts::Accounts;
use crate::enums::PlanFeature;
use crate::http::handlers::api_v1::input::{ApiInput, cast_to_string};
use crate::http::handlers::api_v1::{Owned, find_owned, id_values, sent_ids};
use crate::mcp::Caller;
use crate::models::concerns::{BelongsToSpace, SoftDeletes};
use crate::models::{Account, AutomationRule, Category, Label, McpToolCall, SavingsGoal, Space, Transaction, User};
use crate::services::widgets::preview;
use crate::space_resolver;
use crate::support::json_encoding;

type Answer<T = Value> = Pin<Box<dyn Future<Output = laravel::Result<T>> + Send>>;

/// The answer of a tool the widget preview draws: what the agent reads, and the preview's payload.
pub struct Previewed {
    pub answer: Value,
    pub preview: Value,
}

/// What a call does to the user's data. The client reads it to decide whether to ask first.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    Reads,
    Writes,
    /// Deletes or overwrites what the user already has.
    Destroys,
}

pub struct Tool {
    pub name: &'static str,
    /// At most 200 characters, the limit of `ChatGPT`'s submission form.
    pub description: &'static str,
    pub effect: Effect,
    /// Declared when calling it twice does no more than once.
    pub idempotent: bool,
    /// The JSON Schema of each argument.
    pub arguments: fn() -> Value,
    /// The arguments a call can't leave out.
    pub required: &'static [&'static str],
    /// Neither listed nor callable without the `Forecast` flag (`shouldRegister`).
    pub needs_forecast: bool,
    /// Part of the custom dashboards, whose own gate comes first (`GuardsCustomDashboards`).
    pub needs_dashboards: bool,
    pub respond: fn(ToolCall) -> Answer,
    /// In place of [`Self::respond`], for a tool the chat client draws the widget preview after
    /// (`RendersApp`).
    pub respond_previewed: Option<fn(ToolCall) -> Answer<Previewed>>,
}

/// What a tool that only reads leaves unsaid: `Tool { …, ..READ }`.
pub const READ: Tool = Tool {
    name: "",
    description: "",
    effect: Effect::Reads,
    idempotent: false,
    arguments: || json!({}),
    required: &[],
    needs_forecast: false,
    needs_dashboards: false,
    respond: |_| Box::pin(async { Err(laravel::Error::msg("The tool has no answer.")) }),
    respond_previewed: None,
};

/// [`READ`] for a tool that creates or annotates.
pub const WRITE: Tool = Tool {
    effect: Effect::Writes,
    ..READ
};

/// [`READ`] for a tool that deletes or overwrites.
pub const DESTRUCTIVE: Tool = Tool {
    effect: Effect::Destroys,
    ..READ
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

        let mut definition = json!({
            "name": self.name,
            "title": title,
            "description": self.description,
            "inputSchema": schema,
            "annotations": {
                "title": title,
                "readOnlyHint": self.effect == Effect::Reads,
                "destructiveHint": self.effect == Effect::Destroys,
                // `OpenAI` holds a write tool that says false.
                "openWorldHint": self.effect != Effect::Reads,
            },
        });
        if self.idempotent {
            definition["annotations"]["idempotentHint"] = json!(true);
        }
        if self.respond_previewed.is_some() {
            definition["_meta"] = json!({ "ui": { "resourceUri": preview::URI, "visibility": ["model", "app"] } });
        }

        definition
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
    pub async fn call(&self, caller: &Caller, arguments: Map<String, Value>) -> Value {
        let (text, preview) = match caught(self.run(caller, arguments)).await {
            Ok(Ok((answer, preview))) => (Ok(json_encoding::encode_unescaped(&answer)), preview),
            Ok(Err(refusal)) => (Err(refusal), None),
            Err(error) => (Err(failure(error)), None),
        };
        let is_error = text.is_err();
        let text = text.unwrap_or_else(|refusal| refusal);

        let mut result = json!({ "content": [{ "type": "text", "text": text }], "isError": is_error });
        if let Some(preview) = preview {
            result["_meta"] = json!({ preview::META_KEY: preview });
        }

        result
    }

    async fn run(
        &self,
        caller: &Caller,
        arguments: Map<String, Value>,
    ) -> laravel::Result<Result<(Value, Option<Value>), String>> {
        let user = &caller.user;
        if self.needs_dashboards
            && let Some(refusal) = dashboards_refusal(user).await?
        {
            return Ok(Err(refusal));
        }
        if let Some(refusal) = refusal(user).await? {
            return Ok(Err(refusal));
        }
        if self.effect != Effect::Reads && !caller.can_write {
            return Ok(Err(
                "This token is read-only. Create a read & write token to make changes.".to_owned(),
            ));
        }

        let call = ToolCall {
            user: user.clone(),
            arguments: ApiInput::from_fields(arguments),
        };
        let answer = match self.respond_previewed {
            Some(respond) => {
                let Previewed { answer, preview } = respond(call).await?;

                (answer, Some(preview))
            }
            None => ((self.respond)(call).await?, None),
        };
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

/// Why the dashboard and widget tools don't run for this user: a paid plan, and none of the accounts
/// whose credentials are public.
async fn dashboards_refusal(user: &User) -> laravel::Result<Option<String>> {
    if user.is_restricted_shared_account(&Accounts::current().await?) {
        return Ok(Some(
            "Custom dashboards and widgets are not available on the shared demo and press accounts.".to_owned(),
        ));
    }
    if !user.has_pro_plan().await? {
        return Ok(Some(format!(
            "Custom dashboards and widgets are part of the paid Standard plan, and this user is not on it. Tell the user they can upgrade at {} and ask again afterwards.",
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

/// A refusal the assistant reads (`Response::error`, or a validation error of a tool's own).
pub fn refused(field: &str, message: impl Into<String>) -> laravel::Error {
    let mut invalid = InvalidInput::new();
    invalid.add(field.to_owned(), message.into());

    invalid.into()
}

impl ToolCall {
    /// `$request->filled()`.
    #[must_use]
    pub fn filled(&self, field: &str) -> bool {
        match self.arguments.get(field) {
            None | Some(Value::Null) => false,
            Some(Value::String(text)) => !text.trim().is_empty(),
            Some(_) => true,
        }
    }

    /// `modelInSpace`: the caller's own live row whose id `field` holds. `hint` names the tool that
    /// lists the valid ones.
    async fn own_row<M>(
        &self,
        query: Builder<M>,
        space: &Space,
        field: &str,
        noun: &str,
        hint: &str,
    ) -> laravel::Result<M>
    where
        M: Model + BelongsToSpace + SoftDeletes,
    {
        self.refuse_lists(&[field])?;
        let id = self.arguments.get(field).map(cast_to_string).unwrap_or_default();

        find_owned(query, &self.user, space, &id)
            .await?
            .ok_or_else(|| refused(field, format!("No {noun} with id {id} in space {}. {hint}", space.id)))
    }

    /// The account `field` names.
    ///
    /// # Errors
    ///
    /// Fails with the message for the assistant when it names none of the caller's in the space, or
    /// when the row can't be read.
    pub async fn account(&self, space: &Space, field: &str) -> laravel::Result<Account> {
        self.own_row(
            Account::query(),
            space,
            field,
            "account",
            "Call list_accounts to see valid ids.",
        )
        .await
    }

    /// The transaction `transaction_id` names.
    ///
    /// # Errors
    ///
    /// As [`Self::account`].
    pub async fn transaction(&self, space: &Space) -> laravel::Result<Transaction> {
        let hint = "Call search_transactions to find ids.";

        self.own_row(Transaction::query(), space, "transaction_id", "transaction", hint)
            .await
    }

    /// The category `field` names.
    ///
    /// # Errors
    ///
    /// As [`Self::account`].
    pub async fn category(&self, space: &Space, field: &str) -> laravel::Result<Category> {
        self.own_row(
            Category::query(),
            space,
            field,
            "category",
            "Call list_categories to see valid ids.",
        )
        .await
    }

    /// The label `label_id` names.
    ///
    /// # Errors
    ///
    /// As [`Self::account`].
    pub async fn label(&self, space: &Space) -> laravel::Result<Label> {
        self.own_row(
            Label::query(),
            space,
            "label_id",
            "label",
            "Call list_labels to see valid ids.",
        )
        .await
    }

    /// The automation rule `automation_rule_id` names.
    ///
    /// # Errors
    ///
    /// As [`Self::account`].
    pub async fn automation_rule(&self, space: &Space) -> laravel::Result<AutomationRule> {
        self.own_row(
            AutomationRule::query(),
            space,
            "automation_rule_id",
            "automation rule",
            "Call list_automation_rules to see valid ids.",
        )
        .await
    }

    /// The savings goal `savings_goal_id` names, archived or not.
    ///
    /// # Errors
    ///
    /// As [`Self::account`].
    pub async fn savings_goal(&self, space: &Space) -> laravel::Result<SavingsGoal> {
        self.own_row(
            SavingsGoal::query(),
            space,
            "savings_goal_id",
            "savings goal",
            "Call list_savings_goals to see valid ids.",
        )
        .await
    }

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

    /// Blank text passes the rules of a date, an enum and a boolean, but is none of them: PHP fails
    /// on it later.
    ///
    /// # Errors
    ///
    /// Fails when the field holds it.
    pub fn refuse_blank(&self, field: &str) -> laravel::Result<()> {
        if self.arguments.text(field).is_some_and(|text| text.trim().is_empty()) {
            return Err(laravel::Error::msg(format!("The `{field}` argument is blank.")));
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

        Ok(items.into_iter().map(cast_to_string).collect())
    }

    /// `requestedIds`: the ids sent in `field`, each once, without the ones PHP takes for none.
    ///
    /// # Errors
    ///
    /// As [`Self::texts`].
    pub fn requested_ids(&self, field: &str) -> laravel::Result<IndexSet<String>> {
        Ok(self
            .texts(field)?
            .into_iter()
            .filter(|id| !matches!(id.as_str(), "" | "0"))
            .collect())
    }

    /// `ownRowsInSpace`: the ids sent in `field`, all of which must name the caller's own live rows
    /// of this kind in the space.
    ///
    /// # Errors
    ///
    /// Fails with the message for the assistant when one doesn't, or when the rows can't be read.
    pub async fn own_ids(&self, space: &Space, field: &str, kind: Owned) -> laravel::Result<Vec<Uuid>> {
        let ids = self.requested_ids(field)?;

        let sent = json!(ids);
        if kind.found(&self.user, space, Some(&sent)).await?.len() != ids.len() {
            let (singular, plural) = kind.names();
            let message = format!(
                "One or more {singular} ids are not {plural} of yours in space {}. Call list_{plural} to see valid ids.",
                space.id
            );

            return Err(refused(field, message));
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
