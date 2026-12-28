//! The sweep and `banking:sync` against PHP: the steps `fixtures/banking-sync-sweep.json`
//! ran over random users and bank connections, run again here from the same rows, comparing the
//! command's exit code and output and the jobs each step queued (which connections, full or not,
//! with which trigger). The unique locks a step takes stay for the next steps of its scenario, as
//! in PHP. No step runs a sync, so no provider is asked anything.

use crate::support::provider_replay::compared;
use crate::support::replay;
use app::jobs::banking::{SyncAllBankingConnectionsJob, SyncBankingConnectionJob};
use laravel::queue::{self, QueueFake};
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

const FIXTURE: &str = include_str!("fixtures/banking-sync-sweep.json");

fn app_with_subscriptions() -> Application {
    app::testing::configure()
        .with_env("SUBSCRIPTIONS_ENABLED", "true")
        .create()
}

#[derive(Default)]
struct Seen {
    syncs: usize,
    sweeps: usize,
}

/// The jobs pushed since `seen`, which it moves on, as the fixture's `$pushedSince` lists them.
fn pushed_since(queue: &QueueFake, seen: &mut Seen) -> Value {
    let syncs = queue.pushed::<SyncBankingConnectionJob>();
    let sweeps = queue.pushed::<SyncAllBankingConnectionsJob>();
    let mut new_syncs: Vec<Value> = syncs[seen.syncs..]
        .iter()
        .map(|job| json!([job.banking_connection.id.to_string(), job.full_sync, job.trigger]))
        .collect();
    new_syncs.sort_by(|a, b| a[0].as_str().cmp(&b[0].as_str()));
    let new_sweeps: Vec<bool> = sweeps[seen.sweeps..].iter().map(|job| job.full_sync).collect();
    *seen = Seen {
        syncs: syncs.len(),
        sweeps: sweeps.len(),
    };

    json!({ "syncs": new_syncs, "sweeps": new_sweeps })
}

/// `banking:sync` with the options as PHP's `Artisan::call` got them.
fn command_line(arguments: &Value) -> String {
    let mut line = String::from("banking:sync");
    // PHP encodes no options as `[]`, not `{}`.
    for (option, value) in arguments.as_object().into_iter().flatten() {
        match value {
            Value::Bool(true) => line.push_str(&format!(" {option}")),
            Value::String(value) if value.is_empty() => line.push_str(&format!(" {option}=")),
            Value::String(value) => line.push_str(&format!(" {option}={value}")),
            other => panic!("an option the fixture doesn't give: {other}"),
        }
    }
    line
}

#[laravel::test(app = app_with_subscriptions)]
async fn the_sweep_and_banking_sync_queue_what_was_recorded(app: Application) -> laravel::Result<()> {
    let fixture: Value = serde_json::from_str(FIXTURE)?;
    app.travel_to("2026-12-01T10:20:00Z".parse::<Timestamp>()?);
    let queue = queue::fake();
    let (mut steps, mut commands, mut sweeps, mut syncs) = (0, 0, 0, 0);
    let mut mismatches = Vec::new();

    for (number, scenario) in fixture["scenarios"].as_array().expect("scenarios").iter().enumerate() {
        let mut sql = vec![json!("DELETE FROM banking_connections")];
        sql.extend(scenario["sql"].as_array().expect("inserts").iter().cloned());
        replay(&json!(sql)).await?;
        let mut seen = Seen {
            syncs: queue.pushed::<SyncBankingConnectionJob>().len(),
            sweeps: queue.pushed::<SyncAllBankingConnectionsJob>().len(),
        };

        for (step_number, step) in scenario["steps"].as_array().expect("steps").iter().enumerate() {
            steps += 1;
            let label = format!("scenario {number}, step {step_number} ({})", step["kind"]);
            let mut rust = json!({});
            let mut recorded = json!({ "pushed": step["pushed"] });

            if step["kind"] == "sweep" {
                sweeps += 1;
                let full_sync = step["full"].as_bool().expect("full");
                app.job(SyncAllBankingConnectionsJob { full_sync })
                    .await
                    .assert_succeeded();
            } else {
                commands += 1;
                let result = app.command(&command_line(&step["arguments"])).await;
                let output: Vec<&str> = result
                    .output()
                    .lines()
                    .chain(result.error_output().lines())
                    .map(str::trim)
                    .filter(|line| !line.is_empty())
                    .collect();
                rust["exit"] = json!(result.exit_code());
                rust["output"] = json!(output);
                recorded["exit"] = step["exit"].clone();
                recorded["output"] = step["output"].clone();
            }

            rust["pushed"] = pushed_since(&queue, &mut seen);
            syncs += rust["pushed"]["syncs"].as_array().map_or(0, Vec::len);
            compared(&label, &rust, &recorded, &mut mismatches);
        }
    }

    eprintln!(
        "{} scenarios, {steps} steps ({sweeps} sweeps, {commands} commands), {syncs} syncs queued, {} mismatches",
        fixture["scenarios"].as_array().map_or(0, Vec::len),
        mismatches.len()
    );
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));

    Ok(())
}
