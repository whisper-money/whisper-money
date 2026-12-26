//! Who the MCP tools work for, and the calls they count. What they answer is checked against PHP in
//! `mcp_parity.rs`.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use app::enums::CategoryType;
use app::jobs::ApplySingleAutomationRuleJob;
use app::models::{
    Account, AutomationRule, Category, CreditCardDetail, Label, McpToolCall, PersonalAccessToken, SavingsGoal,
    SavingsGoalPeriod, Transaction, User, WidgetDefinition,
};
use app::services::savings_goals::periods::{self, Targets};
use laravel::cache;
use laravel::db;
use laravel::model::create;
use laravel::process;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::date;
use serde_json::{Value, json};

use crate::support::{repository_file, root_without_a_build};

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
pub async fn call_with(app: &Application, user: &User, abilities: &[&str], params: Value) -> laravel::Result<Value> {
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

pub fn text(result: &Value) -> &str {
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

fn drawing_one_widget_at_a_time() -> Application {
    app::testing::configure()
        .with_env("WIDGETS_RENDER_CONCURRENCY", "1")
        .with_env("APP_BASE_PATH", root_without_a_build().to_string_lossy())
        .create()
}

#[laravel::test(app = drawing_one_widget_at_a_time)]
async fn a_widget_waits_for_a_free_browser_and_needs_the_preview_built(app: Application) -> laravel::Result<()> {
    let browser = process::fake().with("*", process::result().output("{}"));
    let user = User::factory().create().await?;
    let widget = create!(WidgetDefinition::factory() { user_id: user.id }).await?;
    let render = async || {
        let params = json!({ "name": "render_widget", "arguments": { "widget_id": widget.id } });
        let result = call_with(&app, &user, &["mcp:read"], params).await?;
        assert_eq!(result["isError"], true);

        Ok::<_, laravel::Error>(text(&result).to_owned())
    };

    assert!(render().await?.contains("an error on our side"), "it was never built");

    let root = laravel::config().app.base_path.clone();
    let build = root.join("public/build/widget-preview");
    std::fs::create_dir_all(&build)?;
    for file in ["widget-preview.js", "widget-preview.css"] {
        std::fs::write(build.join(file), "")?;
    }

    let own = cache::lock(&format!("widget-render:user:{}", user.id), 60.seconds())?;
    assert!(own.acquire().await?);
    assert!(
        render()
            .await?
            .contains("Another of this user's widgets is being drawn")
    );
    own.release().await?;

    let slot = cache::lock("widget-render:slot:1", 60.seconds())?;
    assert!(slot.acquire().await?);
    assert!(render().await?.contains("Too many widgets are being drawn right now"));
    slot.release().await?;
    browser.assert_nothing_ran();

    // The user's own lock went with the refusal: the next render reaches the browser.
    assert!(render().await?.contains("an error on our side"));
    browser.assert_ran_where(|_| true);
    std::fs::remove_dir_all(&root)?;

    Ok(())
}

#[laravel::test]
async fn list_accounts_presents_the_next_credit_card_payment(app: Application) -> laravel::Result<()> {
    let user = create!(User::factory() { currency_code: "EUR", timezone: "UTC" }).await?;
    app.travel_to("2026-03-10T12:00:00Z".parse::<Timestamp>()?);
    let mut cards = Vec::new();
    for _ in 0..3 {
        let card = create!(Account::factory().credit_card() { user_id: user.id, currency_code: "EUR" }).await?;
        create!(CreditCardDetail::factory() {
            account_id: card.id,
            statement_closing_date: date(2026, 3, 5),
            payment_due_date: date(2026, 3, 20),
        })
        .await?;
        cards.push(card);
    }
    let category = create!(Category::factory() { user_id: user.id, r#type: CategoryType::Expense }).await?;
    create!(Transaction::factory() {
        user_id: user.id,
        account_id: cards[0].id,
        category_id: Some(category.id),
        currency_code: "EUR",
        amount: -4_321,
        transaction_date: date(2026, 3, 1),
    })
    .await?;
    let ledger_reads = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&ledger_reads);
    db::listen(move |query| {
        if query.sql.replace('`', "").to_lowercase().contains("from transactions") {
            counted.fetch_add(1, Ordering::SeqCst);
        }
    });

    let result = call(&app, &user, "list_accounts").await?;

    let answer = text(&result);
    let listed: Value = serde_json::from_str(answer)?;
    let card = listed["accounts"]
        .as_array()
        .and_then(|accounts| accounts.iter().find(|account| account["id"] == json!(cards[0].id)))
        .expect("the card with the purchase");
    let next = &card["credit_card_statement"]["next_payment"];
    assert_eq!(next["amount"], 4_321);
    assert_eq!(next["is_final"], true);
    assert!(next.to_string().contains("2026-03-20"), "{next}");
    assert_eq!(
        card["credit_card_usage"],
        json!({
            "limit": null,
            "used": 4_321,
            "available": null,
            "period_from": "2026-02-06",
            "period_to": "2026-04-05",
        })
    );
    assert!(!answer.contains("daily"));
    // One ledger query per card, never one per row.
    assert_eq!(ledger_reads.load(Ordering::SeqCst), 3);

    Ok(())
}

#[laravel::test]
async fn list_savings_goals_shows_a_month_the_daily_command_has_not_opened_without_writing_it(
    app: Application,
) -> laravel::Result<()> {
    app.travel_to("2026-09-10T00:00:00Z".parse::<Timestamp>()?);
    let user = create!(User::factory() { currency_code: "EUR", timezone: "UTC" }).await?;
    let mut goal = SavingsGoal::factory().monthly(30_000).recycle(&user).create().await?;
    goal.load(SavingsGoal::user).await?;
    periods::advance(&mut Targets::default(), &goal).await?;

    app.travel_to("2026-10-01T00:01:00Z".parse::<Timestamp>()?);
    let result = call(&app, &user, "list_savings_goals").await?;

    assert!(text(&result).contains(r#""current":{"month":"2026-10""#), "{result}");
    let opened = SavingsGoalPeriod::query()
        .filter(SavingsGoalPeriod::savings_goal_id.eq(goal.id))
        .count()
        .await?;
    assert_eq!(opened, 1);

    Ok(())
}

/// `OutOfRangeDateValidationTest`: a year the database can't store is refused by the tool.
#[laravel::test]
async fn the_write_tools_refuse_a_six_digit_year(app: Application) -> laravel::Result<()> {
    let user = User::factory().onboarded().create().await?;
    let account = create!(Account::factory() { user_id: user.id }).await?;
    let transaction = create!(Transaction::factory() { user_id: user.id, account_id: account.id }).await?;

    for (tool, field, day, mut arguments) in [
        (
            "create_transaction",
            "transaction_date",
            "2026-03-04",
            json!({ "account_id": account.id, "description": "Coffee", "amount": -450 }),
        ),
        (
            "update_transaction",
            "transaction_date",
            "2026-03-04",
            json!({ "transaction_id": transaction.id }),
        ),
        (
            "create_balance",
            "balance_date",
            "2026-03-04",
            json!({ "account_id": account.id, "balance": 250_000 }),
        ),
    ] {
        for (date, refused) in [("262213-03-04", true), (day, false)] {
            arguments[field] = json!(date);
            let params = json!({ "name": tool, "arguments": arguments });
            let result = call_with(&app, &user, &["mcp:read", "mcp:write"], params).await?;

            assert_eq!(result["isError"], refused, "{tool} on {date}: {}", text(&result));
        }
    }

    Ok(())
}

/// Of the repository root, where the Claude Code plugin is installed from.
fn repository_json(path: &str) -> Value {
    serde_json::from_str(&repository_file(path)).expect("JSON")
}

#[test]
fn the_marketplace_lists_a_plugin_whose_manifest_carries_the_same_name() {
    let marketplace = repository_json(".claude-plugin/marketplace.json");
    let plugins = marketplace["plugins"].as_array().expect("plugins");
    assert_eq!(plugins.len(), 1);

    let source = plugins[0]["source"].as_str().expect("source");
    let manifest = repository_json(&format!("{source}/.claude-plugin/plugin.json"));

    assert!(manifest["name"].is_string());
    assert_eq!(manifest["name"], plugins[0]["name"]);
}

#[laravel::test]
async fn the_plugin_points_at_the_oauth_endpoint_this_app_serves(app: Application) {
    let servers = repository_json("plugins/whisper-money/.mcp.json");
    let server = &servers["mcpServers"]["whisper-money"];
    assert_eq!(server["type"], "http");
    let url = server["url"].as_str().expect("url");
    let (_, path) = url
        .strip_prefix("https://")
        .and_then(|rest| rest.split_once('/'))
        .expect("an https URL with a path");
    assert_eq!(path, "mcp/oauth");

    // Served, and asking for a token: a path without a route answers 404 or 405.
    app.post("/mcp/oauth")
        .header("Accept", "application/json, text/event-stream")
        .json(json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" }))
        .await
        .assert_unauthorized();
}

/// Claude Code only copies the plugin directory on install, so the skills must live inside it.
#[test]
fn the_plugin_bundles_both_skills_inside_its_directory() {
    for skill in ["whisper-money", "whisper-money-docs"] {
        let text = repository_file(&format!("plugins/whisper-money/skills/{skill}/SKILL.md"));

        assert!(text.contains(&format!("name: {skill}")), "{skill}");
    }
}

async fn press_account() -> laravel::Result<User> {
    create!(User::factory().onboarded().subscribed("active") { email: "prensa@whisper.money", currency_code: "EUR" })
        .await
}

#[laravel::test(app = with_subscriptions)]
async fn the_press_account_reads_through_the_mcp(app: Application) -> laravel::Result<()> {
    let result = call(&app, &press_account().await?, "list_spaces").await?;

    assert_ne!(result["isError"], true, "{result}");

    Ok(())
}

#[laravel::test(app = with_subscriptions)]
async fn the_press_account_writes_through_the_mcp(app: Application) -> laravel::Result<()> {
    let press = press_account().await?;

    let result = call_with(
        &app,
        &press,
        &["mcp:read", "mcp:write"],
        json!({ "name": "create_label", "arguments": { "name": "Prensa", "color": "blue" } }),
    )
    .await?;

    assert_ne!(result["isError"], true, "{result}");
    let created = Label::query()
        .filter(Label::user_id.eq(press.id) & Label::name.eq("Prensa"))
        .count()
        .await?;
    assert_eq!(created, 1);

    Ok(())
}

#[laravel::test]
async fn the_shared_accounts_get_a_wider_mcp_rate_limit(app: Application) -> laravel::Result<()> {
    for (user, limit) in [(press_account().await?, "600"), (User::factory().create().await?, "60")] {
        let (_, token) = PersonalAccessToken::issue(&user, "Claude Code", vec!["mcp:read".to_owned()], None).await?;

        app.post("/mcp")
            .header("Accept", "application/json, text/event-stream")
            .header("Authorization", format!("Bearer {token}"))
            .json(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }))
            .await
            .assert_ok()
            .assert_header("x-ratelimit-limit", limit);
    }

    Ok(())
}
