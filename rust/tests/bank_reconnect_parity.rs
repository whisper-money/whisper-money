//! `email:bank-reconnect`, its one-off backfill and their job against PHP's, over random users: what
//! each run queues and prints, and what each job sends and logs. `fixtures/bank-reconnect.json`
//! ran the same steps from the same rows and recorded the results.

use std::collections::BTreeMap;

use app::jobs::drip::SendBankReconnectEmailJob;
use app::mail::drip::BankReconnectEmail;
use app::models::{User, UserMailLog};
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::{mail, queue};
use serde_json::{Value, json};

use crate::support::drip_replay::{mails_of, output_lines, recorded_mail, restore, sorted};
use crate::support::first_difference;

/// The tables the generator dumps before every step.
const TABLES: [&str; 8] = [
    "users",
    "user_settings",
    "subscriptions",
    "spaces",
    "space_user",
    "banking_connections",
    "user_mail_logs",
    "suppressed_email_addresses",
];

fn app_with(drip: bool) -> Application {
    app::testing::configure()
        .with_env("SUBSCRIPTIONS_ENABLED", "true")
        .with_env("DRIP_EMAILS_ENABLED", if drip { "true" } else { "false" })
        .with_env("DEMO_EMAIL", "demo@whisper.money")
        .with_env("APP_NAME", "Whisper Money")
        .with_env("APP_URL", "https://app.test")
        .create()
}

fn drip_on() -> Application {
    app_with(true)
}

fn drip_off() -> Application {
    app_with(false)
}

async fn logs() -> laravel::Result<Value> {
    let logs = UserMailLog::query().get().await?;

    Ok(sorted(
        logs.iter()
            .map(|log| {
                let sent_at = log.sent_at.strftime("%Y-%m-%d %H:%M:%S").to_string();
                json!([log.user_id, log.email_type, log.email_identifier, sent_at])
            })
            .collect(),
    ))
}

async fn run_step(app: &Application, step: &Value) -> laravel::Result<Value> {
    let queue = queue::fake();
    let fake = mail::fake();
    let mut output = Value::Null;

    if let Some(command) = step["command"].as_str() {
        let result = app.command(command).await;
        result.assert_successful();
        output = json!(output_lines(&format!("{}{}", result.error_output(), result.output())));
    } else {
        let id: Uuid = step["user"].as_str().expect("a user").parse()?;
        let steps_by_connection: BTreeMap<Uuid, i64> = serde_json::from_value(step["steps"].clone())?;
        let user = User::find(id).await?.expect("the user");
        app.job(SendBankReconnectEmailJob {
            user,
            steps_by_connection,
        })
        .await
        .assert_succeeded();
    }

    let pushed = queue
        .pushed::<SendBankReconnectEmailJob>()
        .iter()
        .map(|pushed| {
            let job = pushed.job();
            json!({ "user": job.user.id, "steps": job.steps_by_connection, "queue": pushed.queue() })
        })
        .collect();
    let mut mails = Vec::new();
    mails_of::<BankReconnectEmail>(&fake, &mut mails);

    Ok(json!({
        "pushed": sorted(pushed),
        "mails": sorted(mails),
        "logs": logs().await?,
        "output": output,
    }))
}

async fn replay(app: &Application, drip: bool, at_least: usize) -> laravel::Result<()> {
    let scenarios: Vec<Vec<Value>> = serde_json::from_str(include_str!("fixtures/bank-reconnect.json"))?;
    let (mut compared, mut mismatches) = (0, Vec::new());

    for (index, steps) in scenarios.iter().enumerate() {
        let mut rows = &Value::Null;
        for (number, step) in steps.iter().enumerate() {
            if !step["sql"].is_null() {
                rows = &step["sql"];
            }
            if step["drip"] != drip {
                continue;
            }
            app.travel_to(step["now"].as_str().expect("an instant").parse::<Timestamp>()?);
            restore(&TABLES, rows).await?;
            // Mail goes through the `emails` rate limit, which PHP's mail fake never reaches.
            laravel::rate_limit::clear("emails").await?;

            let rust = run_step(app, step).await?;
            let mails = step["mails"]
                .as_array()
                .expect("mails")
                .iter()
                .cloned()
                .map(recorded_mail);
            let recorded = json!({
                "pushed": sorted(step["pushed"].as_array().expect("pushed").clone()),
                "mails": sorted(mails.collect()),
                "logs": sorted(step["logs"].as_array().expect("logs").clone()),
                "output": step["output"].as_str().map(output_lines),
            });

            compared += 1;
            if let Some(difference) = first_difference(&format!("scenario {index}, step {number}"), &rust, &recorded) {
                mismatches.push(difference);
            }
        }
    }

    assert!(compared >= at_least, "only {compared} steps compared");
    assert!(
        mismatches.is_empty(),
        "{} of {compared} steps differ:\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );

    Ok(())
}

#[laravel::test(app = drip_on)]
async fn broken_banks_are_reminded_of_as_recorded(app: Application) -> laravel::Result<()> {
    replay(&app, true, 250).await
}

#[laravel::test(app = drip_off)]
async fn nobody_is_reminded_with_the_drip_campaign_off_as_recorded(app: Application) -> laravel::Result<()> {
    replay(&app, false, 4).await
}
