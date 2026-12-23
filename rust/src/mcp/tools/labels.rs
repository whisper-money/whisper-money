//! The tools that write labels. A savings goal's label is renamed, archived and deleted with it.

use serde_json::{Value, json};

use super::listings::label_row;
use crate::enums::PALETTE;
use crate::http::handlers::api_v1::input::Validator;
use crate::http::handlers::api_v1::labels;
use crate::mcp::tool::{DESTRUCTIVE, Tool, ToolCall, WRITE};

// @parity mcp:tool:create_label
pub static CREATE_LABEL: Tool = Tool {
    name: "create_label",
    description: "Create a label. Names are unique within the space.",
    arguments: || {
        json!({
            "name": { "type": "string", "description": "Label name (unique within the space)." },
            "color": { "type": "string", "enum": PALETTE, "description": "Label color." },
            "space": { "type": "string", "description": "Space id. Defaults to the personal space." },
        })
    },
    required: &["name", "color"],
    respond: |call| Box::pin(create_label(call)),
    ..WRITE
};

async fn create_label(mut call: ToolCall) -> laravel::Result<Value> {
    let mut validator = Validator::new(&call.arguments);
    labels::create_rules(&mut validator);
    validator.finish()?;

    let space = call.space().await?;
    let label = labels::create(&call.user, &space, &call.arguments).await?;

    Ok(json!({ "label": label_row(&label) }))
}

// @parity mcp:tool:update_label
pub static UPDATE_LABEL: Tool = Tool {
    name: "update_label",
    description: "Edit a label: rename, recolor, or archive/unarchive it. Only the fields you pass are changed. An archived label cannot be assigned to anything new.",
    arguments: || {
        json!({
            "label_id": { "type": "string", "description": "Id of the label to edit." },
            "name": { "type": "string", "description": "New label name (unique within the space)." },
            "color": { "type": "string", "enum": PALETTE, "description": "New label color." },
            "archived": { "type": "boolean", "description": "true to archive the label, false to unarchive it. An archived label stays on the transactions, rules and budgets that already have it and still works in filters and reports, but cannot be added to transactions, rules or new budgets. A savings goal's label cannot be archived." },
            "space": { "type": "string", "description": "Space id. Defaults to the personal space." },
        })
    },
    required: &["label_id"],
    respond: |call| Box::pin(update_label(call)),
    ..DESTRUCTIVE
};

async fn update_label(mut call: ToolCall) -> laravel::Result<Value> {
    let mut validator = Validator::new(&call.arguments);
    labels::update_rules(&mut validator);
    validator.finish()?;

    let space = call.space().await?;
    let mut label = call.label(&space).await?;
    let mut validator = Validator::new(&call.arguments);
    labels::refuse_goal_label_edit(&mut validator, &label, &call.arguments);
    validator.finish()?;
    labels::change(&mut label, &space, &call.arguments).await?;

    Ok(json!({ "label": label_row(&label) }))
}

// @parity mcp:tool:delete_label
pub static DELETE_LABEL: Tool = Tool {
    name: "delete_label",
    description: "Delete a label. It is removed from every transaction it was attached to.",
    arguments: || {
        json!({
            "label_id": { "type": "string", "description": "Id of the label to delete." },
            "space": { "type": "string", "description": "Space id. Defaults to the personal space." },
        })
    },
    required: &["label_id"],
    respond: |call| Box::pin(delete_label(call)),
    ..DESTRUCTIVE
};

async fn delete_label(mut call: ToolCall) -> laravel::Result<Value> {
    let space = call.space().await?;
    let mut label = call.label(&space).await?;
    let mut validator = Validator::new(&call.arguments);
    labels::refuse_goal_label_deletion(&mut validator, &label);
    validator.finish()?;
    labels::delete(&mut label).await?;

    Ok(json!({ "deleted": true, "id": label.id }))
}
