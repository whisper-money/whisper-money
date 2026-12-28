//! The inactive readers' emails and the bank consent warning against PHP's, over random users:
//! what each morning command queues (job, episode or connection) and prints, and what each job
//! sends when it runs (recipient, sender, reply-to, subject, the unsubscribe headers, HTML and
//! text) and logs. `fixtures/inactive.json` ran the same steps from the same rows and
//! recorded the results.

use crate::support::drip_replay::{logs, mails_of, output_lines, recorded_mail, restore, sorted};
use crate::support::first_difference;
use app::jobs::drip::{SendConnectionExpiringEmailJob, SendInactiveBankedEmailJob, SendInactiveNoBankEmailJob};
use app::mail::drip::{ConnectionExpiringEmail, InactiveBankedEmail, InactiveNoBankEmail};
use app::models::{BankingConnection, User};
use app::parity::PortOf;
use laravel::mail::{self, MailFake};
use laravel::queue::{self, Job, QueueFake};
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

/// The tables the generator dumps before every step.
const TABLES: [&str; 12] = [
    "users",
    "user_settings",
    "subscriptions",
    "subscription_items",
    "spaces",
    "space_user",
    "banking_connections",
    "accounts",
    "categories",
    "transactions",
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

fn mails(fake: &MailFake) -> Vec<Value> {
    let mut sent = Vec::new();
    mails_of::<InactiveNoBankEmail>(fake, &mut sent);
    mails_of::<InactiveBankedEmail>(fake, &mut sent);
    mails_of::<ConnectionExpiringEmail>(fake, &mut sent);
    sent
}

/// What the generator records of a queued job: whose it is, the episode or the connection it
/// carries, and where it goes.
fn pushed_of<J: Job + PortOf>(fake: &QueueFake, describe: impl Fn(&J) -> (Uuid, Value, Value), into: &mut Vec<Value>) {
    for pushed in fake.pushed::<J>() {
        let (user, dormant_on, connection) = describe(pushed.job());
        into.push(json!({
            "class": J::STORED_CLASS,
            "user": user.to_string(),
            "dormant_on": dormant_on,
            "connection": connection,
            "delay": pushed.delay().as_secs(),
            "queue": pushed.queue(),
        }));
    }
}

fn pushed(fake: &QueueFake) -> Vec<Value> {
    let mut jobs = Vec::new();
    pushed_of::<SendInactiveNoBankEmailJob>(fake, |job| (job.user.id, json!(job.dormant_on), Value::Null), &mut jobs);
    pushed_of::<SendInactiveBankedEmailJob>(fake, |job| (job.user.id, json!(job.dormant_on), Value::Null), &mut jobs);
    pushed_of::<SendConnectionExpiringEmailJob>(
        fake,
        |job| (job.user.id, Value::Null, json!(job.banking_connection.id)),
        &mut jobs,
    );
    jobs
}

async fn run_job(app: &Application, user_id: Uuid, step: &Value) -> laravel::Result<()> {
    // The worker reloads the models by key, a soft-deleted one included.
    let user = User::query()
        .filter(User::id.eq(user_id))
        .first()
        .await?
        .expect("the user");
    let dormant_on = || step["dormant_on"].as_str().expect("an episode").to_owned();
    let result = match step["job"].as_str().and_then(|class| class.rsplit('\\').next()) {
        Some("SendInactiveNoBankEmailJob") => {
            app.job(SendInactiveNoBankEmailJob {
                user,
                dormant_on: dormant_on(),
            })
            .await
        }
        Some("SendInactiveBankedEmailJob") => {
            app.job(SendInactiveBankedEmailJob {
                user,
                dormant_on: dormant_on(),
            })
            .await
        }
        Some("SendConnectionExpiringEmailJob") => {
            let id: Uuid = step["connection"].as_str().expect("a connection").parse()?;
            let banking_connection = BankingConnection::query()
                .filter(BankingConnection::id.eq(id))
                .first()
                .await?
                .expect("the connection");
            app.job(SendConnectionExpiringEmailJob {
                user,
                banking_connection,
            })
            .await
        }
        other => panic!("no job {other:?}"),
    };
    result.assert_succeeded();

    Ok(())
}

async fn run_step(app: &Application, user_id: Uuid, step: &Value) -> laravel::Result<Value> {
    let queue = queue::fake();
    let fake = mail::fake();
    let mut outcome = json!({});

    match step["kind"].as_str().expect("a kind") {
        "job" => run_job(app, user_id, step).await?,
        "command" => {
            let result = app.command(step["command"].as_str().expect("a command")).await;
            result.assert_successful();
            outcome["output"] = json!(output_lines(&format!("{}{}", result.error_output(), result.output())));
        }
        other => panic!("no step {other}"),
    }

    outcome["pushed"] = sorted(pushed(&queue));
    outcome["mails"] = sorted(mails(&fake));
    outcome["logs"] = logs(user_id).await?;

    Ok(outcome)
}

async fn replay_scenarios(app: &Application, drip: bool, at_least: usize) -> laravel::Result<()> {
    let scenarios: Vec<Value> = serde_json::from_str(include_str!("../fixtures/inactive.json"))?;
    let (mut compared, mut mismatches) = (0, Vec::new());

    for (index, scenario) in scenarios.iter().enumerate() {
        let user_id: Uuid = scenario["user"].as_str().expect("a user").parse()?;
        // A step that starts from the rows of the one before it records none.
        let mut rows = &Value::Null;
        for (number, step) in scenario["steps"].as_array().expect("steps").iter().enumerate() {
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

            let rust = run_step(app, user_id, step).await?;
            let recorded_mails: Vec<Value> = step["mails"]
                .as_array()
                .expect("mails")
                .iter()
                .cloned()
                .map(recorded_mail)
                .collect();
            let mut recorded = json!({
                "pushed": sorted(step["pushed"].as_array().expect("pushed").clone()),
                "mails": sorted(recorded_mails),
                "logs": step["logs"],
            });
            if let Some(output) = step["output"].as_str() {
                recorded["output"] = json!(output_lines(output));
            }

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
async fn inactive_readers_and_expiring_consents_are_written_to_as_recorded(app: Application) -> laravel::Result<()> {
    replay_scenarios(&app, true, 500).await
}

#[laravel::test(app = drip_off)]
async fn nothing_reaches_inactive_readers_with_the_drip_campaign_off_as_recorded(
    app: Application,
) -> laravel::Result<()> {
    replay_scenarios(&app, false, 20).await
}
