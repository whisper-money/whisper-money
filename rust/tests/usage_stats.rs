//! `stats:api-usage` and `stats:mcp-usage`, ported from `tests/Feature/Api/V1/UsageMetricsTest.php`,
//! `tests/Feature/Mcp/McpUsageMetricsTest.php` and `SharedAccountsExcludedFromMetricsTest.php`.

use app::enums::ApiCredential;
use app::models::{ApiRequest, McpToolCall, User};
use laravel::model::create;
use laravel::testing::prelude::*;
use laravel::time::ToSpan;

fn days_ago(days: i64) -> laravel::time::Timestamp {
    laravel::now().timestamp() - (days * 24).hours()
}

#[laravel::test]
async fn reports_api_usage_per_endpoint_status_credential_user_and_day(app: Application) -> laravel::Result<()> {
    let heavy = create!(User::factory() { email: "heavy@example.com" }).await?;
    let light = create!(User::factory() { email: "light@example.com" }).await?;
    for _ in 0..3 {
        create!(ApiRequest::factory() { user_id: heavy.id }).await?;
    }
    create!(ApiRequest::factory().oauth("client-123") {
        user_id: light.id,
        endpoint: "api.v1.transactions.index",
        status: 429_u16,
    })
    .await?;
    create!(ApiRequest::factory() { user_id: light.id, created_at: days_ago(90) }).await?;

    let result = app.command("stats:api-usage --days=30").await;

    result.assert_successful();
    let output = result.output();
    assert!(output.contains("  Requests: 4   Users: 2"), "{output}");
    assert!(
        output.contains("| api.v1.spaces.index       | 3        | 75.0% | 1     |"),
        "{output}"
    );
    assert!(
        output.contains("| api.v1.transactions.index | 1        | 25.0% | 1     |"),
        "{output}"
    );
    assert!(output.contains("| 429    | 1        | 25.0% | 1     |"), "{output}");
    assert!(
        output.contains("| oauth:client-123 | 1        | 25.0% | 1     |"),
        "{output}"
    );
    assert!(
        output.contains("| heavy@example.com | 3        | 1         |"),
        "{output}"
    );
    assert!(
        output.contains("| light@example.com | 1        | 1         |"),
        "{output}"
    );

    Ok(())
}

#[laravel::test]
async fn leaves_the_shared_accounts_out_of_the_api_report(app: Application) -> laravel::Result<()> {
    let press = create!(User::factory() { email: "prensa@whisper.money" }).await?;
    create!(ApiRequest::factory() { user_id: press.id }).await?;

    app.command("stats:api-usage")
        .await
        .assert_successful()
        .assert_output_contains("No API requests in the last 30 days.");

    Ok(())
}

#[laravel::test]
async fn leaves_the_widget_gateways_dashboard_calls_out_of_the_api_report(app: Application) -> laravel::Result<()> {
    create!(ApiRequest::factory() { credential: ApiCredential::Dashboard }).await?;

    app.command("stats:api-usage")
        .await
        .assert_successful()
        .assert_output_contains("No API requests in the last 30 days.");

    Ok(())
}

#[laravel::test]
async fn reports_mcp_usage_per_tool_per_user_and_per_day(app: Application) -> laravel::Result<()> {
    let heavy = create!(User::factory() { email: "heavy@example.com" }).await?;
    let light = create!(User::factory() { email: "light@example.com" }).await?;
    for _ in 0..3 {
        create!(McpToolCall::factory() { user_id: heavy.id, tool: "search_transactions" }).await?;
    }
    create!(McpToolCall::factory() { user_id: light.id, tool: "get_net_worth" }).await?;
    create!(McpToolCall::factory() { user_id: light.id, tool: "search_transactions", created_at: days_ago(90) })
        .await?;

    let result = app.command("stats:mcp-usage --days=30").await;

    result.assert_successful();
    let output = result.output();
    let today = laravel::now().timestamp().strftime("%Y-%m-%d");
    assert!(output.contains("MCP usage — last 30 days"), "{output}");
    assert!(output.contains("  Calls: 4   Users: 2"), "{output}");
    assert!(
        output.contains("| search_transactions | 3     | 75.0% | 1     |"),
        "{output}"
    );
    assert!(output.contains("| heavy@example.com | 3     | 1     |"), "{output}");
    assert!(output.contains(&format!("| {today} | 4     | 2     |")), "{output}");

    Ok(())
}

#[laravel::test]
async fn still_attributes_mcp_calls_made_by_a_user_who_deleted_their_account(app: Application) -> laravel::Result<()> {
    let user =
        create!(User::factory() { email: "churned@example.com", deleted_at: Some(laravel::now().timestamp()) }).await?;
    create!(McpToolCall::factory() { user_id: user.id, tool: "get_net_worth" }).await?;

    app.command("stats:mcp-usage")
        .await
        .assert_successful()
        .assert_output_contains("churned@example.com (deleted)");

    Ok(())
}

#[laravel::test]
async fn reports_nothing_when_there_is_no_mcp_usage_in_the_window(app: Application) {
    app.command("stats:mcp-usage")
        .await
        .assert_successful()
        .assert_output_contains("No MCP tool calls in the last 30 days.");
}

#[laravel::test]
async fn keeps_shared_account_calls_out_of_the_mcp_usage_report(app: Application) -> laravel::Result<()> {
    let press = create!(User::factory() { email: "prensa@whisper.money" }).await?;
    let real = create!(User::factory() { email: "real@example.com" }).await?;
    for _ in 0..2 {
        create!(McpToolCall::factory() { user_id: press.id }).await?;
    }
    create!(McpToolCall::factory() { user_id: real.id }).await?;

    let result = app.command("stats:mcp-usage --days=30").await;

    result
        .assert_successful()
        .assert_output_contains("real@example.com")
        .assert_output_missing("prensa@whisper.money");
    assert!(result.output().contains("  Calls: 1   Users: 1"), "{}", result.output());

    Ok(())
}

#[laravel::test]
async fn reports_no_mcp_usage_at_all_when_only_the_shared_accounts_called(app: Application) -> laravel::Result<()> {
    let demo = create!(User::factory() { email: "demo@whisper.money" }).await?;
    create!(McpToolCall::factory() { user_id: demo.id }).await?;

    app.command("stats:mcp-usage")
        .await
        .assert_successful()
        .assert_output_contains("No MCP tool calls in the last 30 days.");

    Ok(())
}

#[laravel::test]
async fn reads_days_and_top_as_php_casts_them_and_draws_php_tables(app: Application) -> laravel::Result<()> {
    let user = create!(User::factory() { email: "pat@example.com" }).await?;
    let gone = create!(User::factory() {
        email: "gone@example.com",
        deleted_at: Some(laravel::now().timestamp()),
    })
    .await?;
    for _ in 0..2 {
        create!(ApiRequest::factory() { user_id: user.id }).await?;
    }
    create!(ApiRequest::factory().oauth("client-1") { user_id: gone.id, status: 404_u16 }).await?;

    let result = app.command("stats:api-usage --days=0 --top=abc").await;

    result.assert_successful();
    let output = result.output();
    let today = laravel::now().timestamp().strftime("%Y-%m-%d").to_string();
    assert!(
        output.starts_with(&format!(
            "\nAPI usage — last 1 day (since {today})\n  Requests: 3   Users: 2\n"
        )),
        "{output}"
    );
    assert!(
        output.contains(
            "By credential\n\
             +----------------+----------+-------+-------+\n\
             | Credential     | Requests | %     | Users |\n\
             +----------------+----------+-------+-------+\n\
             | pat            | 2        | 66.7% | 1     |\n\
             | oauth:client-1 | 1        | 33.3% | 1     |\n\
             +----------------+----------+-------+-------+\n"
        ),
        "{output}"
    );
    assert!(output.contains("By user (top 1)\n"), "{output}");
    assert!(
        output.contains(&format!(
            "By day\n+------------+----------+-------+\n| Day        | Requests | Users |\n+------------+----------+-------+\n| {today} | 3        | 2     |\n"
        )),
        "{output}"
    );
    assert_eq!(result.error_output(), "");

    Ok(())
}

#[laravel::test]
async fn marks_a_deleted_api_caller(app: Application) -> laravel::Result<()> {
    let gone =
        create!(User::factory() { email: "gone@example.com", deleted_at: Some(laravel::now().timestamp()) }).await?;
    create!(ApiRequest::factory() { user_id: gone.id }).await?;

    app.command("stats:api-usage")
        .await
        .assert_successful()
        .assert_output_contains("| gone@example.com (deleted) | 1        | 1         |");

    Ok(())
}

/// Carbon's date for a window this long falls before year 0, which MySQL can't compare a row with,
/// so PHP reports nothing.
#[laravel::test]
async fn a_window_opening_before_year_zero_finds_nothing_as_in_php(app: Application) -> laravel::Result<()> {
    create!(McpToolCall::factory() { created_at: days_ago(1) }).await?;

    app.command("stats:mcp-usage --days=3000000")
        .await
        .assert_successful()
        .assert_output_contains("No MCP tool calls in the last 3000000 days.");
    app.command("stats:mcp-usage --days=730000")
        .await
        .assert_successful()
        .assert_output_contains("  Calls: 1   Users: 1");

    Ok(())
}
