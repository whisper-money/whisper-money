//! The commands page (`AdminTest.php`'s commands tests), with every run faked: nothing here starts
//! a real command. `the_runs_match_php_over_random_input` replays
//! `fixtures/admin-commands-by-php.json`.

use laravel::process::{self, Invocation};
use laravel::testing::prelude::*;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{admin, admin_app};
use crate::support::first_difference;
use app::models::User;
use laravel::model::create;

/// The arguments a faked run was given, the program (this app itself) left out.
fn arguments(invocation: &Invocation) -> Vec<String> {
    invocation
        .arguments()
        .iter()
        .map(|argument| argument.to_string_lossy().into_owned())
        .collect()
}

#[laravel::test(app = admin_app)]
async fn the_commands_page_lists_the_curated_commands_for_the_admin(app: Application) -> laravel::Result<()> {
    let admin = admin().await?;

    app.get("/admin/commands")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia()
        .component("admin/commands")
        .equals("commands.Diagnostics.banking:health", true)
        .equals("commands.Maintenance.demo:reset", false)
        .equals("result", Value::Null);

    Ok(())
}

#[laravel::test(app = admin_app)]
async fn the_commands_page_and_a_run_are_a_404_for_anyone_but_the_admin(app: Application) -> laravel::Result<()> {
    let processes = process::fake();
    let user = User::factory().create().await?;

    app.get("/admin/commands").acting_as(&user).await.assert_not_found();
    app.post("/admin/run")
        .acting_as(&user)
        .json(json!({ "command": "resend:sync" }))
        .await
        .assert_not_found();
    processes.assert_nothing_ran();

    Ok(())
}

#[laravel::test(app = admin_app)]
async fn a_command_off_the_list_or_arguments_that_smuggle_a_second_one_are_rejected(
    app: Application,
) -> laravel::Result<()> {
    let processes = process::fake();
    let admin = admin().await?;

    app.post("/admin/run")
        .acting_as(&admin)
        .json(json!({ "command": "migrate:fresh" }))
        .await
        .assert_status(422)
        .assert_invalid(&["command"]);
    app.post("/admin/run")
        .acting_as(&admin)
        .json(json!({ "command": "banking:health", "arguments": "; rm -rf $(pwd)" }))
        .await
        .assert_status(422)
        .assert_invalid(&["arguments"]);
    app.post("/admin/run")
        .acting_as(&admin)
        .json(json!({ "command": "demo:reset", "arguments": "--email=victim@whisper.test" }))
        .await
        .assert_status(422)
        .assert_invalid(&["arguments"]);
    processes.assert_nothing_ran();

    Ok(())
}

#[laravel::test(app = admin_app)]
async fn the_arguments_the_curated_commands_need_reach_the_command_split_as_symfony_splits_them(
    app: Application,
) -> laravel::Result<()> {
    let admin = admin().await?;
    let cases: [(&str, &str, &[&str]); 4] = [
        (
            "banking:notify-outage",
            r#""Banco Mediolanum" --country=ES --force"#,
            &["banking:notify-outage", "Banco Mediolanum", "--country=ES", "--force"],
        ),
        (
            "banking:notify-users",
            r#""Trade Republic" resources/notices/my-notice --dry-run"#,
            &[
                "banking:notify-users",
                "Trade Republic",
                "resources/notices/my-notice",
                "--dry-run",
            ],
        ),
        (
            "user:delete",
            "someone@whisper.money --force",
            &["user:delete", "someone@whisper.money", "--force"],
        ),
        (
            "stats:mcp-usage",
            "--days=7 --top=5",
            &["stats:mcp-usage", "--days=7", "--top=5"],
        ),
    ];

    for (command, given, expected) in cases {
        let processes = process::fake();
        app.post("/admin/run")
            .acting_as(&admin)
            .json(json!({ "command": command, "arguments": given }))
            .await
            .assert_status(302);

        let mut expected = expected
            .iter()
            .map(|argument| (*argument).to_owned())
            .collect::<Vec<_>>();
        expected.push("--no-interaction".to_owned());
        processes.assert_ran_where(move |invocation| arguments(invocation) == expected);
    }

    Ok(())
}

#[laravel::test(app = admin_app)]
async fn a_run_goes_back_with_its_line_exit_code_and_output(app: Application) -> laravel::Result<()> {
    let _processes = process::fake().with("*", process::result().output("Every bank is fine.\n").exit_code(0));
    let admin = admin().await?;

    let response = app
        .post("/admin/run")
        .acting_as(&admin)
        .from("http://localhost/admin/commands")
        .json(json!({ "command": "banking:health", "arguments": "--history-days=3" }))
        .await;

    response.assert_redirect_to("http://localhost/admin/commands");
    let result = response.session("commandResult").cloned().unwrap_or_default();
    assert_eq!(result["command"], "banking:health --history-days=3 --no-interaction");
    assert_eq!(result["exit_code"], 0);
    assert_eq!(result["output"], "Every bank is fine.\n");
    assert!(result["duration_ms"].is_u64());
    assert!(result["ran_at"].as_str().is_some_and(|at| at.ends_with("+00:00")));

    Ok(())
}

#[laravel::test(app = admin_app)]
async fn a_command_that_fails_keeps_what_it_printed_and_why(app: Application) -> laravel::Result<()> {
    let _processes = process::fake().with(
        "*",
        process::result()
            .output("Halfway through…\n")
            .error_output("The provider timed out\n")
            .exit_code(1),
    );
    let admin = admin().await?;

    let response = app
        .post("/admin/run")
        .acting_as(&admin)
        .json(json!({ "command": "resend:sync", "arguments": "" }))
        .await;

    let result = response.session("commandResult").cloned().unwrap_or_default();
    assert_eq!(result["command"], "resend:sync --no-interaction");
    assert_eq!(result["exit_code"], 1);
    assert_eq!(result["output"], "Halfway through…\nThe provider timed out\n");

    Ok(())
}

#[laravel::test(app = admin_app)]
async fn a_command_that_runs_out_of_time_is_a_failed_run_with_what_it_printed(app: Application) -> laravel::Result<()> {
    let _processes = process::fake().with("*", process::result().output("Started\n").timed_out());
    let admin = admin().await?;

    let response = app
        .post("/admin/run")
        .acting_as(&admin)
        .json(json!({ "command": "resend:sync" }))
        .await;

    let result = response.session("commandResult").cloned().unwrap_or_default();
    assert_eq!(result["exit_code"], 1);
    assert!(
        result["output"]
            .as_str()
            .is_some_and(|output| output.starts_with("Started\n"))
    );

    Ok(())
}

#[laravel::test(app = admin_app)]
async fn the_result_of_a_run_is_handed_back_to_the_commands_page(app: Application) -> laravel::Result<()> {
    let admin = admin().await?;
    let result = json!({
        "command": "resend:sync", "exit_code": 0, "output": "Done.", "duration_ms": 12, "ran_at": "2026-12-20T10:00:00+00:00",
    });

    app.get("/admin/commands")
        .acting_as(&admin)
        .with_session(json!({ "commandResult": result }))
        .await
        .assert_inertia()
        .component("admin/commands")
        .equals("result.output", "Done.");

    Ok(())
}

#[derive(Deserialize)]
struct Case {
    body: Value,
    status: u16,
    errors: Option<Value>,
    line: Option<String>,
    tokens: Option<Vec<String>>,
}

#[laravel::test(app = admin_app)]
async fn the_runs_match_php_over_random_input(app: Application) -> laravel::Result<()> {
    let cases: Vec<Case> = serde_json::from_str(include_str!("../../fixtures/admin-commands-by-php.json"))?;
    assert!(cases.len() >= 300, "the fixture has {} cases", cases.len());
    let admin = create!(User::factory() { email: super::ADMIN_EMAIL }).await?;

    for (index, case) in cases.iter().enumerate() {
        let processes = process::fake();
        let response = app.post("/admin/run").acting_as(&admin).json(case.body.clone()).await;
        let status = response.status().as_u16();

        // PHP looks a listed `command` up as an array key when `arguments` is there too, and
        // crashes; that is reported in the pull request. Here the list is refused as any other
        // command off the list.
        if case.status == 500 {
            assert_eq!(status, 422, "case {index}: {}", case.body);
            assert!(response.json()["errors"]["command"].is_array(), "case {index}");
            processes.assert_nothing_ran();
            continue;
        }

        assert_eq!(
            status,
            case.status,
            "case {index}: {} answered {}",
            case.body,
            response.json()
        );
        if let Some(errors) = &case.errors {
            if let Some(difference) = first_difference("errors", &response.json()["errors"], errors) {
                panic!("case {index} ({}): {difference}", case.body);
            }
            processes.assert_nothing_ran();
        }
        if let (Some(line), Some(tokens)) = (&case.line, &case.tokens) {
            let result = response.session("commandResult").cloned().unwrap_or_default();
            assert_eq!(result["command"], json!(line), "case {index}");
            let tokens = tokens.clone();
            processes.assert_ran_where(move |invocation| arguments(invocation) == tokens);
        }
    }

    Ok(())
}

/// The page offers what a run can start: each line is a command of this app.
#[laravel::test(app = admin_app)]
async fn every_curated_command_exists(app: Application) -> laravel::Result<()> {
    let admin = admin().await?;
    let mut groups = Value::Null;
    app.get("/admin/commands")
        .acting_as(&admin)
        .await
        .assert_inertia()
        .satisfies("commands", |commands: Value| {
            groups = commands;
            true
        });

    let lines: Vec<&String> = groups
        .as_object()
        .expect("the groups")
        .values()
        .flat_map(|commands| commands.as_object().expect("a group").keys())
        .collect();
    assert_eq!(lines.len(), 18);
    for line in lines {
        let name = line.split(' ').next().unwrap_or_default();
        app.command(&format!("{name} --help")).await.assert_successful();
    }

    Ok(())
}
