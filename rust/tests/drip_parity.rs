//! The onboarding drip campaign and the paywall follow-up against PHP's, over random users: what
//! signing up queues, what each job sends when it runs (recipient, sender, reply-to, subject, the
//! unsubscribe headers, HTML and text) and logs, what the paywall follow-up's morning run and
//! `email:test-scheduled-drip` queue. `fixtures/drip.json` ran the same steps from the same
//! rows and recorded the results.

use crate::support::drip_replay::{logs, mails_of, output_lines, recorded_mail, restore, sorted};
use crate::support::first_difference;
use app::events::Registered;
use app::jobs::drip::{
    SendFeedbackEmailJob, SendImportHelpEmailJob, SendOnboardingReminderEmailJob, SendPaywallFollowUpEmailJob,
    SendPromoCodeEmailJob, SendWelcomeEmailJob,
};
use app::mail::drip::{
    FeedbackEmail, ImportHelpEmail, OnboardingReminderEmail, PaywallFollowUpEmail, PromoCodeEmail, WelcomeEmail,
};
use app::models::User;
use app::parity::PortOf;
use laravel::mail::{self, MailFake};
use laravel::queue::{self, Job, QueueFake};
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

/// The tables the generator dumps before every step, and the ones signing up writes besides.
const TABLES: [&str; 14] = [
    "users",
    "user_settings",
    "subscriptions",
    "subscription_items",
    "spaces",
    "space_user",
    "labels",
    "transactions",
    "label_transaction",
    "user_mail_logs",
    "suppressed_email_addresses",
    "categories",
    "accounts",
    "notifications",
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
    mails_of::<WelcomeEmail>(fake, &mut sent);
    mails_of::<OnboardingReminderEmail>(fake, &mut sent);
    mails_of::<ImportHelpEmail>(fake, &mut sent);
    mails_of::<FeedbackEmail>(fake, &mut sent);
    mails_of::<PromoCodeEmail>(fake, &mut sent);
    mails_of::<PaywallFollowUpEmail>(fake, &mut sent);
    sent
}

fn pushed_of<J: Job + PortOf>(fake: &QueueFake, user: impl Fn(&J) -> Uuid, into: &mut Vec<Value>) {
    for pushed in fake.pushed::<J>() {
        into.push(json!({
            "class": J::STORED_CLASS,
            "user": user(pushed.job()).to_string(),
            "delay": pushed.delay().as_secs(),
            "queue": pushed.queue(),
        }));
    }
}

fn pushed(fake: &QueueFake) -> Vec<Value> {
    let mut jobs = Vec::new();
    pushed_of::<SendWelcomeEmailJob>(fake, |job| job.user.id, &mut jobs);
    pushed_of::<SendOnboardingReminderEmailJob>(fake, |job| job.user.id, &mut jobs);
    pushed_of::<SendPromoCodeEmailJob>(fake, |job| job.user.id, &mut jobs);
    pushed_of::<SendImportHelpEmailJob>(fake, |job| job.user.id, &mut jobs);
    pushed_of::<SendFeedbackEmailJob>(fake, |job| job.user.id, &mut jobs);
    pushed_of::<SendPaywallFollowUpEmailJob>(fake, |job| job.user.id, &mut jobs);
    jobs
}

async fn run_step(app: &Application, user_id: Uuid, step: &Value) -> laravel::Result<Value> {
    let queue = queue::fake();
    let fake = mail::fake();
    let mut outcome = json!({});

    match step["kind"].as_str().expect("a kind") {
        "registered" => {
            let user = User::find(user_id).await?.expect("the user");
            Registered { user }.dispatch().await?;
        }
        "job" => {
            let user = User::find(user_id).await?.expect("the user");
            let class = step["job"].as_str().expect("a job");
            let result = match class.rsplit('\\').next().expect("a name") {
                "SendWelcomeEmailJob" => app.job(SendWelcomeEmailJob { user }).await,
                "SendOnboardingReminderEmailJob" => app.job(SendOnboardingReminderEmailJob { user }).await,
                "SendImportHelpEmailJob" => app.job(SendImportHelpEmailJob { user }).await,
                "SendFeedbackEmailJob" => app.job(SendFeedbackEmailJob { user }).await,
                "SendPromoCodeEmailJob" => app.job(SendPromoCodeEmailJob { user }).await,
                "SendPaywallFollowUpEmailJob" => app.job(SendPaywallFollowUpEmailJob { user }).await,
                other => panic!("no job {other}"),
            };
            result.assert_succeeded();
        }
        "command" => {
            let command = match step["command"].as_str().expect("a command") {
                "email:test-scheduled-drip" => format!(
                    "email:test-scheduled-drip {}{}",
                    step["email"].as_str().expect("an email"),
                    if step["force"] == true { " --force" } else { "" }
                ),
                other => other.to_owned(),
            };
            let result = app.command(&command).await;
            result.assert_exit_code(u8::try_from(step["exit"].as_u64().unwrap_or(0)).unwrap_or(1));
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
    let scenarios: Vec<Value> = serde_json::from_str(include_str!("fixtures/drip.json"))?;
    let (mut compared, mut mismatches) = (0, Vec::new());

    for (index, scenario) in scenarios.iter().enumerate() {
        let user_id: Uuid = scenario["user"].as_str().expect("a user").parse()?;
        for (number, step) in scenario["steps"].as_array().expect("steps").iter().enumerate() {
            if step["drip"] != drip {
                continue;
            }
            app.travel_to(step["now"].as_str().expect("an instant").parse::<Timestamp>()?);
            restore(&TABLES, &step["sql"]).await?;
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
async fn the_drip_campaign_runs_as_recorded(app: Application) -> laravel::Result<()> {
    replay_scenarios(&app, true, 400).await
}

#[laravel::test(app = drip_off)]
async fn nothing_is_queued_with_the_drip_campaign_off_as_recorded(app: Application) -> laravel::Result<()> {
    replay_scenarios(&app, false, 10).await
}
