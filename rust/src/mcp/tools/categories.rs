//! The tools that write categories.

use serde_json::{Value, json};

use crate::enums::PALETTE;
use crate::http::handlers::api_v1::categories::{self, DIRECTIONS, STRATEGIES, TYPES};
use crate::http::handlers::api_v1::enum_value;
use crate::http::handlers::api_v1::input::Validator;
use crate::mcp::tool::{DESTRUCTIVE, Tool, ToolCall, WRITE};
use crate::models::{Category, Space};

// @parity mcp:tool:create_category
pub static CREATE_CATEGORY: Tool = Tool {
    name: "create_category",
    description: "Create a category. A child (parent_id set) inherits its parent type and cashflow direction; a root follows its own type. Categories can be nested up to 3 levels deep.",
    arguments: || {
        json!({
            "name": { "type": "string", "description": "Category name (unique among its siblings)." },
            "icon": { "type": "string", "description": "Icon name (e.g. ShoppingBag, Home, Car)." },
            "color": { "type": "string", "enum": PALETTE, "description": "Category color." },
            "type": { "type": "string", "enum": TYPES, "description": "Category type. Ignored for children (they inherit the parent type)." },
            "parent_id": { "type": "string", "description": "Optional parent category id to nest under." },
            "cashflow_direction": { "type": "string", "enum": DIRECTIONS, "description": "Only used for transfer-type roots; otherwise derived automatically." },
            "space": { "type": "string", "description": "Space id. Defaults to the personal space." },
        })
    },
    required: &["name", "icon", "color", "type"],
    respond: |call| Box::pin(create_category(call)),
    ..WRITE
};

async fn create_category(mut call: ToolCall) -> laravel::Result<Value> {
    validate(&call, true)?;
    let space = call.space().await?;
    let parent = parent(&call, &space).await?;
    let category = categories::create(&call.user, &space, &call.arguments, parent.as_ref()).await?;

    Ok(json!({ "category": category_row(&category) }))
}

// @parity mcp:tool:update_category
pub static UPDATE_CATEGORY: Tool = Tool {
    name: "update_category",
    description: "Edit a category. Only the fields you pass are changed. Moving it under a parent (or clearing parent_id to make it a root) re-derives its type/cashflow and cascades the type to its descendants.",
    arguments: || {
        json!({
            "category_id": { "type": "string", "description": "Id of the category to edit." },
            "name": { "type": "string", "description": "New category name." },
            "icon": { "type": "string", "description": "New icon name." },
            "color": { "type": "string", "enum": PALETTE, "description": "New category color." },
            "type": { "type": "string", "enum": TYPES, "description": "New type (ignored while the category has a parent)." },
            "parent_id": { "type": "string", "description": "New parent id, or null to make it a root." },
            "cashflow_direction": { "type": "string", "enum": DIRECTIONS, "description": "Only used for transfer-type roots; otherwise derived automatically." },
            "space": { "type": "string", "description": "Space id. Defaults to the personal space." },
        })
    },
    required: &["category_id"],
    respond: |call| Box::pin(update_category(call)),
    ..DESTRUCTIVE
};

async fn update_category(mut call: ToolCall) -> laravel::Result<Value> {
    validate(&call, false)?;
    let space = call.space().await?;
    let category = call.category(&space, "category_id").await?;
    let parent = parent(&call, &space).await?;
    let category = categories::change(category, &space, &call.arguments, parent).await?;

    Ok(json!({ "category": category_row(&category) }))
}

fn validate(call: &ToolCall, creating: bool) -> laravel::Result<()> {
    let mut validator = Validator::new(&call.arguments);
    categories::field_rules(&mut validator, creating);

    validator.finish()
}

/// The category `parent_id` names, if it names any.
async fn parent(call: &ToolCall, space: &Space) -> laravel::Result<Option<Category>> {
    if !call.filled("parent_id") {
        return Ok(None);
    }

    call.category(space, "parent_id").await.map(Some)
}

fn category_row(category: &Category) -> Value {
    json!({
        "id": category.id,
        "name": category.name,
        "icon": category.icon,
        "color": category.color,
        "type": enum_value(category.r#type),
        "cashflow_direction": enum_value(category.cashflow_direction),
        "parent_id": category.parent_id,
    })
}

// @parity mcp:tool:delete_category
pub static DELETE_CATEGORY: Tool = Tool {
    name: "delete_category",
    description: "Delete a category, uncategorizing its transactions. strategy decides its children: \"reparent\" (default) lifts them to its parent, \"promote\" makes them roots, \"cascade\" deletes the subtree too.",
    arguments: || {
        json!({
            "category_id": { "type": "string", "description": "Id of the category to delete." },
            "strategy": { "type": "string", "enum": STRATEGIES, "description": "How to handle child categories. Defaults to \"reparent\"." },
            "space": { "type": "string", "description": "Space id. Defaults to the personal space." },
        })
    },
    required: &["category_id"],
    respond: |call| Box::pin(delete_category(call)),
    ..DESTRUCTIVE
};

async fn delete_category(mut call: ToolCall) -> laravel::Result<Value> {
    let mut validator = Validator::new(&call.arguments);
    categories::strategy_rule(&mut validator);
    validator.finish()?;

    let space = call.space().await?;
    let category = call.category(&space, "category_id").await?;
    let strategy = categories::delete(&category, &call.arguments).await?;

    Ok(json!({ "deleted": true, "id": category.id, "strategy": enum_value(strategy) }))
}
