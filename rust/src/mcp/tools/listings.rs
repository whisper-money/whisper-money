//! The tools that list what the user has. Like the web app and the API, one shows only the user's
//! own rows of a space, never another member's.

use serde_json::{Map, Value, json};

use crate::http::handlers::api_v1::enum_value;
use crate::mcp::tool::{Tool, ToolCall};
use crate::models::concerns::{Archivable, SoftDeletes};
use crate::models::{Account, AutomationRule, Category, Label, User, php_date};
use crate::services::achievements::progress;
use crate::services::credit_cards::CreditCardStatements;
use crate::space_resolver::owned_in_space;
use crate::support::php_value;

fn no_arguments() -> Value {
    json!({})
}

fn space_argument() -> Value {
    json!({
        "space": {
            "description": "Space id to query. Defaults to the personal space.",
            "type": "string",
        },
    })
}

// @parity mcp:tool:list_spaces
pub static SPACES: Tool = Tool {
    name: "list_spaces",
    description: "List the spaces the user can access (personal and shared). Pass a space id to the other tools' `space` argument to query a specific one.",
    read_only: true,
    arguments: no_arguments,
    respond: |call| Box::pin(spaces(call)),
};

async fn spaces(call: ToolCall) -> laravel::Result<Value> {
    let spaces: Vec<Value> = call
        .user
        .accessible_spaces()
        .await?
        .iter()
        .map(|space| {
            json!({
                "id": space.id,
                "name": space.name,
                "personal": space.personal,
                "is_current": call.user.current_space_id == Some(space.id),
            })
        })
        .collect();

    Ok(json!({ "spaces": spaces }))
}

// @parity mcp:tool:list_accounts
pub static ACCOUNTS: Tool = Tool {
    name: "list_accounts",
    description: "List the user's accounts in a space and whether each is bank-connected. Bookkeeping records only: no tool moves money between them or to anyone; the user does that at their bank.",
    read_only: true,
    arguments: space_argument,
    respond: |call| Box::pin(accounts(call)),
};

async fn accounts(mut call: ToolCall) -> laravel::Result<Value> {
    let space = call.space().await?;
    let accounts = Account::query()
        .filter(owned_in_space::<Account>(&call.user, &space) & Account::not_deleted())
        .with((Account::bank, Account::credit_card_detail))
        .order_by(Account::name)
        .get()
        .await?;

    let mut shown = Vec::with_capacity(accounts.len());
    for account in &accounts {
        shown.push(account_row(account, &call.user).await?);
    }

    Ok(json!({ "space_id": space.id, "accounts": shown }))
}

/// `PresentsAccounts`: a credit card also carries its limit, its statement and what is in use of
/// it, without the day-by-day series the app's chart reads.
async fn account_row(account: &Account, user: &User) -> laravel::Result<Value> {
    let bank = account.bank.try_loaded().and_then(Option::as_ref);
    let mut row = Map::from_iter([
        ("id".to_owned(), json!(account.id)),
        ("name".to_owned(), json!(account.name)),
        ("type".to_owned(), json!(account.r#type)),
        ("currency".to_owned(), json!(account.currency_code)),
        ("bank".to_owned(), json!(bank.map(|bank| &bank.name))),
        ("is_connected".to_owned(), json!(account.is_connected())),
        ("ownership_percentage".to_owned(), json!(account.ownership_percentage)),
    ]);
    row.extend(CreditCardStatements::default().present_for(account, user).await?);
    if let Some(Value::Object(usage)) = row.get_mut("credit_card_usage") {
        usage.shift_remove("daily");
    }

    Ok(Value::Object(row))
}

// @parity mcp:tool:list_categories
pub static CATEGORIES: Tool = Tool {
    name: "list_categories",
    description: "List the user's categories in a space. Categories form a tree via parent_id; use the ids to filter search_transactions or spending_by_category.",
    read_only: true,
    arguments: space_argument,
    respond: |call| Box::pin(categories(call)),
};

async fn categories(mut call: ToolCall) -> laravel::Result<Value> {
    let space = call.space().await?;
    let categories: Vec<Value> = Category::query()
        .filter(owned_in_space::<Category>(&call.user, &space) & Category::not_deleted())
        .order_by(Category::name)
        .get()
        .await?
        .iter()
        .map(|category| {
            json!({
                "id": category.id,
                "name": category.name,
                "type": enum_value(category.r#type),
                "cashflow_direction": enum_value(category.cashflow_direction),
                "parent_id": category.parent_id,
            })
        })
        .collect();

    Ok(json!({ "space_id": space.id, "categories": categories }))
}

// @parity mcp:tool:list_labels
pub static LABELS: Tool = Tool {
    name: "list_labels",
    description: "List the user's labels in a space. Use the ids with label_transaction or rule actions. Archived ones are listed and flagged: they work in filters but cannot be newly assigned.",
    read_only: true,
    arguments: space_argument,
    respond: |call| Box::pin(labels(call)),
};

async fn labels(mut call: ToolCall) -> laravel::Result<Value> {
    let space = call.space().await?;
    let labels: Vec<Value> = Label::query()
        .filter(owned_in_space::<Label>(&call.user, &space) & Label::not_deleted())
        .order_by(Label::name)
        .get()
        .await?
        .iter()
        .map(|label| {
            json!({
                "id": label.id,
                "name": label.name,
                "color": label.color,
                "archived": label.is_archived(),
                "archived_at": label.archived_at.map(php_date::iso8601),
            })
        })
        .collect();

    Ok(json!({ "space_id": space.id, "labels": labels }))
}

// @parity mcp:tool:list_automation_rules
pub static AUTOMATION_RULES: Tool = Tool {
    name: "list_automation_rules",
    description: "List the user's automation rules in a space, lowest priority number first. Use the ids with update_automation_rule, delete_automation_rule and apply_automation_rule.",
    read_only: true,
    arguments: space_argument,
    respond: |call| Box::pin(automation_rules(call)),
};

async fn automation_rules(mut call: ToolCall) -> laravel::Result<Value> {
    let space = call.space().await?;
    let rules: Vec<Value> = AutomationRule::query()
        .filter(owned_in_space::<AutomationRule>(&call.user, &space) & AutomationRule::not_deleted())
        .with(AutomationRule::labels)
        .order_by(AutomationRule::priority)
        .order_by(AutomationRule::title)
        .get()
        .await?
        .iter()
        .map(automation_rule_row)
        .collect();

    Ok(json!({ "space_id": space.id, "automation_rules": rules }))
}

/// `PresentsAutomationRules`, from a rule with its labels loaded.
fn automation_rule_row(rule: &AutomationRule) -> Value {
    let labels: Vec<Value> = rule
        .labels
        .try_loaded()
        .unwrap_or_default()
        .iter()
        .map(|label| json!({ "id": label.id, "name": label.name }))
        .collect();

    json!({
        "id": rule.id,
        "title": rule.title,
        "priority": rule.priority,
        "rules_json": php_value::as_php_array(&rule.rules_json),
        "action_category_id": rule.action_category_id,
        "action_note": rule.action_note,
        "origin": enum_value(rule.origin),
        "labels": labels,
    })
}

// @parity mcp:tool:list_achievements
pub static ACHIEVEMENTS: Tool = Tool {
    name: "list_achievements",
    description: "List the user's medals: the ones earned, the next rung to aim at on each track with how far along they are, and the ones beyond it, which stay nameless. Plus the unlocked count and saving streak.",
    read_only: true,
    arguments: no_arguments,
    respond: |call| Box::pin(async move { progress::for_user(&call.user).await }),
};
