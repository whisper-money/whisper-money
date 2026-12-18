//! The onboarding drip campaign and the paywall follow-up against PHP's, over random users: what
//! signing up queues, what each job sends when it runs (recipient, sender, reply-to, subject, the
//! unsubscribe headers, HTML and text) and logs, what the paywall follow-up's morning run and
//! `email:test-scheduled-drip` queue. `fixtures/drip-by-php.php` ran the same steps from the same
//! rows and recorded the results.

mod support;

use app::events::Registered;
use app::jobs::drip::{
    SendFeedbackEmailJob, SendImportHelpEmailJob, SendOnboardingReminderEmailJob, SendPaywallFollowUpEmailJob,
    SendPromoCodeEmailJob, SendWelcomeEmailJob,
};
use app::mail::drip::{
    FeedbackEmail, ImportHelpEmail, OnboardingReminderEmail, PaywallFollowUpEmail, PromoCodeEmail, WelcomeEmail,
};
use app::models::{User, UserMailLog};
use app::parity::PortOf;
use laravel::db;
use laravel::mail::{self, MailFake, Mailable};
use laravel::queue::{self, Job, QueueFake};
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use regex::Regex;
use serde_json::{Value, json};
use support::{first_difference, replay};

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

/// Starts a step from the rows PHP had before it.
async fn restore(sql: &Value) -> laravel::Result<()> {
    let mut wipe = String::from("SET FOREIGN_KEY_CHECKS=0;");
    for table in TABLES {
        wipe.push_str(&format!("DELETE FROM `{table}`;"));
    }
    wipe.push_str("SET FOREIGN_KEY_CHECKS=1;");
    db::default_connection()?
        .query(db::AssertSqlSafe(wipe))
        .unprepared()
        .await?;

    replay(sql).await
}

/// The parts of a mail that can't match byte for byte: the unsubscribe link's signature (each side
/// signs with its own key) and the footer's year (PHP's real clock).
fn normalized(text: &str) -> String {
    let signature = Regex::new("signature=[0-9a-f]{64}").expect("a pattern");
    let year = Regex::new("\u{a9} \\d{4} ").expect("a pattern");

    year.replace_all(&signature.replace_all(text, "signature=…"), "\u{a9} YEAR ")
        .into_owned()
}

fn mails_of<M: Mailable + PortOf>(fake: &MailFake, into: &mut Vec<Value>) {
    for queued in fake.queued::<M>() {
        let address = |address: &laravel::mail::Address| json!([address.email(), address.name()]);
        let mut headers = serde_json::Map::new();
        for (name, value) in queued.headers() {
            if name.starts_with("List-Unsubscribe") {
                headers.insert(name.clone(), json!(normalized(value)));
            }
        }
        into.push(json!({
            "class": M::PHP_CLASS,
            "to": queued.to().first().map(address),
            "from": address(queued.from()),
            "reply_to": queued.reply_to().iter().map(address).collect::<Vec<_>>(),
            "subject": queued.subject(),
            "headers": headers,
            "html": normalized(queued.html().unwrap_or_default()),
            "text": normalized(queued.text().unwrap_or_default()),
        }));
    }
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
            "class": J::PHP_CLASS,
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

async fn logs(user: Uuid) -> laravel::Result<Value> {
    let mut logs = UserMailLog::query()
        .filter(UserMailLog::user_id.eq(user))
        .get()
        .await?
        .into_iter()
        .map(|log| {
            json!({
                "email_type": log.email_type.as_str(),
                "email_identifier": log.email_identifier,
                "sent_at": log.sent_at.strftime("%Y-%m-%d %H:%M:%S").to_string(),
            })
        })
        .collect::<Vec<_>>();
    logs.sort_by_key(|log| format!("{}|{}", log["email_type"], log["email_identifier"]));

    Ok(json!(logs))
}

/// A command's lines as words and cells: the framework draws tables with box characters where
/// Symfony draws ASCII, and PHP's buffered output squeezes the spacing and the ellipsis.
fn output_lines(output: &str) -> Vec<String> {
    let spaces = Regex::new(r"\s+").expect("a pattern");
    let dots = Regex::new(r"\.{2,}").expect("a pattern");
    output
        .lines()
        .map(|line| line.replace(['│', '┆'], "|"))
        .map(|line| {
            dots.replace_all(&spaces.replace_all(line.trim(), " "), ".")
                .into_owned()
        })
        .filter(|line| !line.is_empty() && !line.starts_with(['+', '┌', '╞', '├', '└', '╰', '╭']))
        .collect()
}

fn sorted(mut values: Vec<Value>) -> Value {
    values.sort_by_key(ToString::to_string);
    json!(values)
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
    let scenarios: Vec<Value> = serde_json::from_str(include_str!("fixtures/drip-by-php.json"))?;
    let (mut compared, mut mismatches) = (0, Vec::new());

    for (index, scenario) in scenarios.iter().enumerate() {
        let user_id: Uuid = scenario["user"].as_str().expect("a user").parse()?;
        for (number, step) in scenario["steps"].as_array().expect("steps").iter().enumerate() {
            if step["drip"] != drip {
                continue;
            }
            app.travel_to(step["now"].as_str().expect("an instant").parse::<Timestamp>()?);
            restore(&step["sql"]).await?;
            // Mail goes through the `emails` rate limit, which PHP's mail fake never reaches.
            laravel::rate_limit::clear("emails").await?;

            let rust = run_step(app, user_id, step).await?;
            let mut php_mails = step["mails"].as_array().expect("mails").clone();
            for mail in &mut php_mails {
                // The generator's libxml (2.14 and later) writes a no-break space as is; the one
                // CI and production run, and so the Rust inliner, as `&nbsp;`.
                let html = mail["html"].as_str().unwrap_or_default().replace('\u{a0}', "&nbsp;");
                mail["html"] = json!(normalized(&html));
                mail["text"] = json!(normalized(mail["text"].as_str().unwrap_or_default()));
                // The framework writes a recipient's domain in its IDNA form, lower case, where
                // Symfony keeps the case; domains match regardless, and sign-up stores emails in
                // lower case anyway.
                if let Some((local, domain)) = mail["to"][0].as_str().and_then(|to| to.rsplit_once('@')) {
                    mail["to"][0] = json!(format!("{local}@{}", domain.to_lowercase()));
                }
                if let Some(headers) = mail["headers"].as_object_mut() {
                    for value in headers.values_mut() {
                        *value = json!(normalized(value.as_str().unwrap_or_default()));
                    }
                }
            }
            let mut php = json!({
                "pushed": sorted(step["pushed"].as_array().expect("pushed").clone()),
                "mails": sorted(php_mails),
                "logs": step["logs"],
            });
            if let Some(output) = step["output"].as_str() {
                php["output"] = json!(output_lines(output));
            }

            compared += 1;
            if let Some(difference) = first_difference(&format!("scenario {index}, step {number}"), &rust, &php) {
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
async fn the_drip_campaign_runs_as_php_runs_it(app: Application) -> laravel::Result<()> {
    replay_scenarios(&app, true, 400).await
}

#[laravel::test(app = drip_off)]
async fn nothing_is_queued_with_the_drip_campaign_off_as_in_php(app: Application) -> laravel::Result<()> {
    replay_scenarios(&app, false, 10).await
}
