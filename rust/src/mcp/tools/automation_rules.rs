//! The tools that write automation rules, and the one that runs a rule over what already exists.

use laravel::str::Uuid;
use laravel::validation::Sometimes;
use serde_json::{Value, json};

use super::listings::automation_rule_row;
use super::transactions::shown_transactions;
use crate::http::handlers::api_v1::Owned;
use crate::http::handlers::api_v1::automation_rules::{
    LABEL_LIST_RULES, NOTE_RULES, priority_value, title_and_priority_rules,
};
use crate::http::handlers::api_v1::input::{Validator, filled_text};
use crate::http::handlers::boolean_input;
use crate::mcp::tool::{DESTRUCTIVE, Tool, ToolCall, WRITE, refused};
use crate::models::{AutomationRule, Space};
use crate::services::automation_rules::applier::{self, RuleApplication};
use crate::services::automation_rules::conditions;
use crate::services::automation_rules::writer::{self, RuleFields};

// @parity mcp:tool:create_automation_rule
pub static CREATE_AUTOMATION_RULE: Tool = Tool {
    name: "create_automation_rule",
    description: "Create an automation rule that auto-applies a category and/or labels to matching transactions. At least one action (action_category_id or action_label_ids) is required; see rules_json for its format.",
    arguments: || {
        json!({
            "title": { "type": "string", "description": "Human-readable rule name." },
            "priority": { "type": "integer", "minimum": 0, "description": "Lower numbers are evaluated first." },
            "rules_json": { "type": "object", "description": conditions::DESCRIPTION },
            "action_category_id": { "type": "string", "description": "Category id to assign to matching transactions." },
            "action_label_ids": { "type": "array", "items": { "type": "string" }, "description": "Label ids to attach to matching transactions. Archived labels (see list_labels) are refused." },
            "action_note": { "type": "string", "description": "Note to append to matching transactions." },
            "space": { "type": "string", "description": "Space id. Defaults to the personal space." },
        })
    },
    required: &["title", "priority", "rules_json"],
    respond: |call| Box::pin(create_automation_rule(call)),
    ..WRITE
};

async fn create_automation_rule(mut call: ToolCall) -> laravel::Result<Value> {
    validate(&call, true)?;
    let space = call.space().await?;
    let rules_json = rules_json(&call)?;
    let label_ids = call.own_ids(&space, "action_label_ids", Owned::Labels).await?;
    let fields = RuleFields {
        rules_json: Some(rules_json.clone()),
        action_category_id: Sometimes::Present(category_id(&call, &space).await?),
        ..plain_fields(&call)
    };
    let rule = writer::create(&call.user, &space, fields, &label_ids).await?;
    let mut rule = applier::loaded(rule).await?.rule;
    // As sent: PHP doesn't read the new rule back, and the column sorts an object's keys.
    rule.rules_json = rules_json;

    Ok(json!({ "automation_rule": automation_rule_row(&rule) }))
}

// @parity mcp:tool:update_automation_rule
pub static UPDATE_AUTOMATION_RULE: Tool = Tool {
    name: "update_automation_rule",
    description: "Edit an automation rule. Only the fields you pass are changed. The rule must always keep at least one action (a category or labels). See create_automation_rule for the rules_json format.",
    arguments: || {
        json!({
            "automation_rule_id": { "type": "string", "description": "Id of the automation rule to edit." },
            "title": { "type": "string", "description": "New rule name." },
            "priority": { "type": "integer", "minimum": 0, "description": "New priority (lower is evaluated first)." },
            "rules_json": { "type": "object", "description": format!("Replacement condition object (it replaces the rule's conditions entirely). {}", conditions::DESCRIPTION) },
            "action_category_id": { "type": "string", "description": "New category id to assign, or null to clear." },
            "action_label_ids": { "type": "array", "items": { "type": "string" }, "description": "Replacement set of label ids (replaces all existing labels). A newly added archived label is refused; ones the rule already has can stay, and are skipped when it runs." },
            "action_note": { "type": "string", "description": "New note to append, or null to clear." },
            "space": { "type": "string", "description": "Space id. Defaults to the personal space." },
        })
    },
    required: &["automation_rule_id"],
    respond: |call| Box::pin(update_automation_rule(call)),
    ..DESTRUCTIVE
};

async fn update_automation_rule(mut call: ToolCall) -> laravel::Result<Value> {
    validate(&call, false)?;
    let space = call.space().await?;
    let mut rule = call.automation_rule(&space).await?;
    let mut fields = plain_fields(&call);
    if call.arguments.has("rules_json") {
        fields.rules_json = Some(rules_json(&call)?);
    }
    if call.arguments.has("action_category_id") {
        fields.action_category_id = Sometimes::Present(category_id(&call, &space).await?);
    }
    let label_ids = if call.arguments.has("action_label_ids") {
        Some(call.own_ids(&space, "action_label_ids", Owned::Labels).await?)
    } else {
        None
    };
    let rule = writer::update(&mut rule, fields, label_ids.as_deref()).await?;

    Ok(json!({ "automation_rule": shown(rule).await? }))
}

/// `AutomationRuleWriter::createRules`, or `updateRules`.
fn validate(call: &ToolCall, creating: bool) -> laravel::Result<()> {
    let mut validator = Validator::new(&call.arguments);
    title_and_priority_rules(&mut validator, creating);

    validator
        .field("action_note", &NOTE_RULES)
        .field("action_label_ids", &LABEL_LIST_RULES)
        .finish()
}

/// The validated fields that name no row.
fn plain_fields(call: &ToolCall) -> RuleFields {
    let input = &call.arguments;

    RuleFields {
        title: input.text("title").map(str::to_owned),
        priority: input.get("priority").map(priority_value),
        action_note: if input.has("action_note") {
            Sometimes::Present(filled_text(input.get("action_note")))
        } else {
            Sometimes::Missing
        },
        ..RuleFields::default()
    }
}

/// `DecodesRulesJson`: the conditions, sent as an object or as its JSON text.
fn rules_json(call: &ToolCall) -> laravel::Result<Value> {
    let sent = match call.arguments.get("rules_json") {
        Some(Value::String(text)) => serde_json::from_str(text).unwrap_or(Value::Null),
        Some(sent) => sent.clone(),
        None => Value::Null,
    };

    match conditions::error(&sent, "rules_json") {
        Some(message) => Err(refused("rules_json", message)),
        None => Ok(sent),
    }
}

/// The category `action_category_id` names, if it names any.
async fn category_id(call: &ToolCall, space: &Space) -> laravel::Result<Option<Uuid>> {
    if !call.filled("action_category_id") {
        return Ok(None);
    }

    Ok(Some(call.category(space, "action_category_id").await?.id))
}

async fn shown(rule: AutomationRule) -> laravel::Result<Value> {
    Ok(automation_rule_row(&applier::loaded(rule).await?.rule))
}

// @parity mcp:tool:delete_automation_rule
pub static DELETE_AUTOMATION_RULE: Tool = Tool {
    name: "delete_automation_rule",
    description: "Delete an automation rule. Transactions it already categorized keep their category; the rule simply stops running on future transactions.",
    arguments: || {
        json!({
            "automation_rule_id": { "type": "string", "description": "Id of the automation rule to delete." },
            "space": { "type": "string", "description": "Space id. Defaults to the personal space." },
        })
    },
    required: &["automation_rule_id"],
    respond: |call| Box::pin(delete_automation_rule(call)),
    ..DESTRUCTIVE
};

async fn delete_automation_rule(mut call: ToolCall) -> laravel::Result<Value> {
    let space = call.space().await?;
    let mut rule = call.automation_rule(&space).await?;
    writer::delete(&mut rule).await?;

    Ok(json!({ "deleted": true, "id": rule.id }))
}

// @parity mcp:tool:apply_automation_rule
pub static APPLY_AUTOMATION_RULE: Tool = Tool {
    name: "apply_automation_rule",
    description: "Apply an automation rule to transactions that already exist — rules otherwise only run on new ones. Previews the matches by default; pass dry_run false to actually apply them.",
    arguments: || {
        json!({
            "automation_rule_id": { "type": "string", "description": "Id of the automation rule to apply. Call list_automation_rules to see valid ids." },
            "dry_run": { "type": "boolean", "description": "Default true: report how many transactions the rule matches, with a sample of them, and change nothing. Pass false to actually apply the rule's category, labels and note." },
            "only_uncategorized": { "type": "boolean", "description": "Default true: skip transactions that already have a category (or, for a label-only rule, already carry every label it would add). Passing false makes the rule overwrite categories the user or another rule already set, so preview that combination before applying it." },
            "space": { "type": "string", "description": "Space id. Defaults to the personal space." },
        })
    },
    required: &["automation_rule_id"],
    respond: |call| Box::pin(apply_automation_rule(call)),
    ..DESTRUCTIVE
};

async fn apply_automation_rule(mut call: ToolCall) -> laravel::Result<Value> {
    let space = call.space().await?;
    let rule = applier::loaded(call.automation_rule(&space).await?).await?;
    let flag = |field: &str| call.arguments.get(field).is_none_or(boolean_input);
    let application = applier::apply_in_space(&rule, space.id, flag("dry_run"), flag("only_uncategorized")).await?;
    let id = rule.rule.id;

    Ok(match application {
        RuleApplication::Preview { total, sample } => json!({
            "dry_run": true,
            "automation_rule_id": id,
            "total_matches": total,
            "sample": shown_transactions(&sample).await?,
            "next_step": if total == 0 {
                "Nothing matched, so there is nothing to apply. Widen the rule with update_automation_rule, or set only_uncategorized false to include transactions that already have a category.".to_owned()
            } else {
                format!("Nothing was changed. Call apply_automation_rule again with dry_run false to apply the rule to all {total} matching transactions.")
            },
        }),
        RuleApplication::Queued { total } => json!({
            "status": "queued",
            "automation_rule_id": id,
            "total": total,
            "message": "Too many transactions to apply inline, so this finishes in the background over the next few minutes. There is no progress tool: call apply_automation_rule with dry_run true again to see what the rule still matches.",
        }),
        // `applied` counts the transactions the rule ran over, `updated` the ones it changed.
        RuleApplication::Done {
            total,
            applied,
            updated,
        } => json!({
            "status": "done",
            "automation_rule_id": id,
            "total": total,
            "applied": applied,
            "updated": updated,
        }),
    })
}
