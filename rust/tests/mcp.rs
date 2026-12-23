//! Who the MCP tools work for, and the calls they count. What they answer is checked against PHP in
//! `mcp_parity.rs`.

use app::jobs::ApplySingleAutomationRuleJob;
use app::models::{Account, AutomationRule, Category, McpToolCall, PersonalAccessToken, Transaction, User};
use laravel::model::create;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

fn with_subscriptions() -> Application {
    app::testing::configure()
        .with_env("SUBSCRIPTIONS_ENABLED", "true")
        .create()
}

/// The result of calling `tool` with a new read-only token of the user's.
async fn call(app: &Application, user: &User, tool: &str) -> laravel::Result<Value> {
    call_with(app, user, &["mcp:read"], json!({ "name": tool })).await
}

/// The result of a call with a new token of the user's that has `abilities`.
async fn call_with(app: &Application, user: &User, abilities: &[&str], params: Value) -> laravel::Result<Value> {
    let abilities = abilities.iter().map(ToString::to_string).collect();
    let (_, token) = PersonalAccessToken::issue(user, "Claude Code", abilities, None).await?;
    let response = app
        .post("/mcp")
        .header("Accept", "application/json, text/event-stream")
        .header("Authorization", format!("Bearer {token}"))
        .json(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": params }))
        .await;
    response.assert_ok();
    let answer: Value = serde_json::from_str(&response.text()).expect("JSON");

    Ok(answer["result"].clone())
}

fn text(result: &Value) -> &str {
    result["content"][0]["text"].as_str().expect("text")
}

async fn recorded(user: &User) -> laravel::Result<Vec<String>> {
    McpToolCall::query()
        .filter(McpToolCall::user_id.eq(user.id))
        .order_by(McpToolCall::tool)
        .pluck(McpToolCall::tool)
        .await
}

#[laravel::test(app = with_subscriptions)]
async fn blocks_read_tools_when_subscriptions_are_enabled_and_the_user_has_no_paid_plan(
    app: Application,
) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    let result = call(&app, &user, "list_spaces").await?;

    assert_eq!(result["isError"], true);
    assert_eq!(
        text(&result),
        format!(
            "A paid (Standard) plan is required to use the Whisper Money MCP. Upgrade your account at {}",
            laravel::url::to("/subscribe")
        )
    );
    // `does not record calls rejected by the plan gate`.
    assert!(recorded(&user).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn records_a_row_per_tool_call_named_after_the_tool(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    for tool in ["list_spaces", "list_spaces", "list_accounts"] {
        assert_eq!(call(&app, &user, tool).await?["isError"], false);
    }

    assert_eq!(recorded(&user).await?, ["list_accounts", "list_spaces", "list_spaces"]);

    Ok(())
}

#[laravel::test]
async fn the_demo_account_never_drives_the_server(app: Application) -> laravel::Result<()> {
    let demo = User::factory().create().email("demo@whisper.money").await?;

    let result = call(&app, &demo, "list_spaces").await?;

    assert_eq!(result["isError"], true);
    assert_eq!(
        text(&result),
        "The demo account cannot be connected to an AI assistant."
    );
    assert!(recorded(&demo).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn a_large_apply_goes_to_the_queue_instead_of_running_inline(app: Application) -> laravel::Result<()> {
    let queue = laravel::queue::fake();
    let user = User::factory().create().await?;
    let account = create!(Account::factory() { user_id: user.id }).await?;
    let category = create!(Category::factory() { user_id: user.id }).await?;
    let rule = create!(AutomationRule::factory() {
        user_id: user.id,
        rules_json: json!({ "in": ["grocery", { "var": "description" }] }),
        action_category_id: Some(category.id),
    })
    .await?;
    for _ in 0..101 {
        create!(Transaction::factory() {
            user_id: user.id,
            account_id: account.id,
            description: "Grocery Store",
            category_id: None::<Uuid>,
        })
        .await?;
    }

    let arguments = json!({ "automation_rule_id": rule.id, "dry_run": false });
    let params = json!({ "name": "apply_automation_rule", "arguments": arguments });
    let result = call_with(&app, &user, &["mcp:read", "mcp:write"], params).await?;

    let answer: Value = serde_json::from_str(text(&result)).expect("JSON");
    assert_eq!((&answer["status"], &answer["total"]), (&json!("queued"), &json!(101)));
    queue.assert_pushed_times::<ApplySingleAutomationRuleJob>(1);
    let categorized = Transaction::query()
        .filter(Transaction::user_id.eq(user.id))
        .filter(Transaction::category_id.eq(category.id))
        .count()
        .await?;
    assert_eq!(categorized, 0);

    Ok(())
}
