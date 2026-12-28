//! `banking:health` against PHP, replaying `fixtures/bank-health.json`: from the same
//! connections and sync logs it must print the same report and alert the owners about the same banks,
//! run after run. Then the alert as rendered, `diffForHumans()`, and the schedule entry.

// The replay sets the recipients through the test hooks, which CI builds the tests with.
#![cfg_attr(not(feature = "test-hooks"), allow(dead_code, unused_imports))]

use app::mail::bank_health::{BankHealthAlertEmail, BrokenBank};
use app::support::dates::diff_for_humans;
use laravel::mail;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

use crate::support::{drip_replay, provider_replay::compared};

const FIXTURE: &str = include_str!("../fixtures/bank-health.json");

const TABLES: [&str; 3] = ["cache", "banking_sync_logs", "banking_connections"];

fn app_like_the_fixtures() -> Application {
    app::testing::configure()
        .with_env("APP_NAME", "Whisper Money")
        .with_env("APP_URL", "https://app.test")
        .create()
}

#[cfg(feature = "test-hooks")]
fn app_with_config_overrides() -> Application {
    app::testing::create()
}

fn fixture() -> Value {
    serde_json::from_str(FIXTURE).expect("the fixture parses")
}

fn cases<'a>(fixture: &'a Value, kind: &str) -> &'a Vec<Value> {
    fixture[kind].as_array().expect("cases")
}

fn text(value: &Value) -> &str {
    value.as_str().expect("text")
}

fn command_line(step: &Value) -> Vec<String> {
    let mut line = vec!["banking:health".to_owned()];
    // PHP encodes no options as an empty object.
    for (option, value) in step["arguments"].as_object().expect("arguments") {
        line.push(match value {
            Value::Bool(_) => option.clone(),
            value => format!("{option}={}", text(value)),
        });
    }

    line
}

#[cfg(feature = "test-hooks")]
#[laravel::test(app = app_with_config_overrides)]
async fn the_report_and_the_alerts_are_the_recorded_ones(app: Application) -> laravel::Result<()> {
    let fixture = fixture();
    let hooks = laravel::resolve::<app::test_hooks::TestState>().await?;
    let mut mismatches = Vec::new();
    let mut steps = 0;

    for (number, scenario) in cases(&fixture, "scenarios").iter().enumerate() {
        drip_replay::restore(&TABLES, &scenario["sql"]).await?;
        for (index, step) in cases(scenario, "steps").iter().enumerate() {
            app.travel_to(text(&step["at"]).parse::<Timestamp>()?);
            hooks.set_config(serde_json::from_value(
                json!({ "mail.report_recipients": step["recipients"] }),
            )?);
            let fake = mail::fake();
            let result = app.command_args(command_line(step)).await;
            let mails: Vec<Value> = fake
                .sent::<BankHealthAlertEmail>()
                .iter()
                .map(|mail| {
                    let to: Vec<&str> = mail.to().iter().map(|address| address.email()).collect();
                    let alert = mail.mailable();
                    json!([
                        to,
                        alert.banks,
                        alert.repeat_after_days,
                        alert.looks_like_provider_outage
                    ])
                })
                .collect();
            let rust = json!({ "exit": result.exit_code(), "output": result.output(), "mails": mails });
            let recorded = json!({ "exit": step["exit"], "output": step["output"], "mails": step["mails"] });
            let label = format!("{number}.{index} {:?}", command_line(step));
            compared(&label, &rust, &recorded, &mut mismatches);
            steps += 1;
        }
    }

    assert!(steps > 300, "the fixture has steps");
    assert!(
        mismatches.is_empty(),
        "{} of {steps} runs differ:\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );
    Ok(())
}

#[laravel::test(app = app_like_the_fixtures)]
async fn the_alert_renders_as_recorded(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-12-01T10:20:00Z".parse::<Timestamp>()?);
    let fixture = fixture();
    let mut mismatches = Vec::new();

    for case in cases(&fixture, "mails") {
        let banks = cases(case, "banks")
            .iter()
            .map(|bank| BrokenBank {
                display_name: text(&bank["display_name"]).to_owned(),
                reason: text(&bank["reason"]).to_owned(),
                notify_command: text(&bank["notify_command"]).to_owned(),
            })
            .collect();
        let email = mail::render(BankHealthAlertEmail {
            banks,
            repeat_after_days: case["days"].as_i64().expect("days"),
            looks_like_provider_outage: case["provider"] == true,
        })?;
        assert!(email.attachments().is_empty());
        let rust = json!({
            "subject": email.subject(),
            "html": drip_replay::normalized(email.html().unwrap_or_default()),
            "text": drip_replay::normalized(email.text().unwrap_or_default()),
        });
        // The generator's libxml writes a no-break space as is (see `drip_replay::recorded_mail`).
        let html = text(&case["html"]).replace('\u{a0}', "&nbsp;");
        let recorded = json!({
            "subject": case["subject"],
            "html": drip_replay::normalized(&html),
            "text": drip_replay::normalized(text(&case["text"])),
        });
        compared(text(&case["subject"]), &rust, &recorded, &mut mismatches);
    }

    assert_eq!(cases(&fixture, "mails").len(), 3);
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
    Ok(())
}

#[test]
fn times_ago_read_as_carbon_writes_them() {
    let fixture = fixture();
    let moment =
        |value: &Value| -> Timestamp { format!("{}Z", text(value).replace(' ', "T")).parse().expect("a moment") };
    let wrong: Vec<String> = cases(&fixture, "ago")
        .iter()
        .filter_map(|case| {
            let ours = diff_for_humans(moment(&case[1]), moment(&case[0]));
            (ours != text(&case[2])).then(|| format!("{case}: {ours}"))
        })
        .collect();

    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[laravel::test]
async fn the_alert_is_scheduled(app: Application) -> laravel::Result<()> {
    let listed = app
        .command("schedule:list")
        .await
        .assert_successful()
        .output()
        .to_owned();
    let entry = listed.lines().find(|line| line.starts_with("banking:health --email"));

    // The hour is Madrid's, a filter the list doesn't show (see `schedule.rs`).
    assert!(entry.is_some_and(|line| line.contains("30 * * * *")), "{listed}");
    Ok(())
}
