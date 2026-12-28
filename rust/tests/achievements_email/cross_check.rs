//! The day's medal email against PHP's, over random readers: what `SendAchievementsEmailJob` queues
//! (recipient, sender, subject, the unsubscribe headers, the pictures it carries, HTML and text) and
//! logs, and what a visit run's medals queue. `fixtures/achievements-email.json` ran the same
//! steps from the same rows and recorded the results.

use app::jobs::drip::SendAchievementsEmailJob;
use app::mail::drip::AchievementsEmail;
use app::models::{Achievement, User};
use app::services::achievements::awarder;
use app::services::achievements::card::DISK;
use laravel::mail::{self, MailFake};
use laravel::process;
use laravel::queue::{self, QueueFake};
use laravel::storage;
use laravel::str::Uuid;
use laravel::stream::TryStreamExt;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use regex::Regex;
use serde_json::{Value, json};

use crate::support::chromium::chromium;
use crate::support::drip_replay::{logs, normalized, recorded_mail, restore, sorted};
use crate::support::first_difference;

/// The tables a step starts from, and the bell rows a visit writes besides.
const TABLES: [&str; 10] = [
    "users",
    "user_settings",
    "suppressed_email_addresses",
    "subscriptions",
    "subscription_items",
    "spaces",
    "space_user",
    "achievements",
    "user_mail_logs",
    "notifications",
];

fn app() -> Application {
    app::testing::configure()
        .with_env("SUBSCRIPTIONS_ENABLED", "true")
        .with_env("DRIP_EMAILS_ENABLED", "true")
        .with_env("APP_NAME", "Whisper Money")
        .with_env("APP_URL", "https://app.test")
        .create()
}

async fn keys_of(ids: &[Uuid]) -> laravel::Result<Vec<String>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let mut keys: Vec<String> = Achievement::query()
        .filter(Achievement::id.is_in(ids.to_vec()))
        .pluck(Achievement::key)
        .await?;
    keys.sort();

    Ok(keys)
}

async fn pushed(fake: &QueueFake) -> laravel::Result<Vec<Value>> {
    let mut jobs = Vec::new();
    for pushed in fake.pushed::<SendAchievementsEmailJob>() {
        let job = pushed.job();
        jobs.push(json!({
            "user": job.user.id.to_string(),
            "medals": keys_of(&job.achievement_ids).await?,
            "queue": pushed.queue(),
        }));
    }

    Ok(jobs)
}

fn mails(fake: &MailFake) -> Vec<Value> {
    fake.queued::<AchievementsEmail>()
        .iter()
        .map(|queued| {
            let address = |address: &laravel::mail::Address| json!([address.email(), address.name()]);
            let headers: serde_json::Map<String, Value> = queued
                .headers()
                .iter()
                .filter(|(name, _)| name.starts_with("List-Unsubscribe"))
                .map(|(name, value)| (name.clone(), json!(normalized(value))))
                .collect();
            json!({
                "to": queued.to().first().map(address),
                "from": address(queued.from()),
                "reply_to": queued.reply_to().iter().map(address).collect::<Vec<_>>(),
                "subject": queued.subject(),
                "headers": headers,
                "pictures": queued
                    .attachments()
                    .iter()
                    .map(|picture| json!([picture.file_name(), picture.mime_type()]))
                    .collect::<Vec<_>>(),
                "queue": queued.queue(),
                "html": normalized(queued.html().unwrap_or_default()),
                "text": normalized(queued.text().unwrap_or_default()),
            })
        })
        .collect()
}

async fn medals(user: Uuid) -> laravel::Result<Value> {
    let mut medals: Vec<(String, String)> = Achievement::query()
        .filter(Achievement::user_id.eq(user))
        .get()
        .await?
        .into_iter()
        .map(|medal| (medal.key, medal.achieved_on.to_string()))
        .collect();
    medals.sort();

    Ok(json!(medals))
}

/// The cards on the disk, whose names carry the language, region, amount and badge they were
/// drawn with.
async fn cards() -> laravel::Result<Vec<String>> {
    let mut files: Vec<String> = storage::disk(DISK)?.all_files("").try_collect().await?;
    files.sort();

    Ok(files)
}

async fn run_step(app: &Application, user_id: Uuid, step: &Value) -> laravel::Result<Value> {
    let _browser = if step["browser"] == true {
        chromium().0
    } else {
        process::fake().with("*", process::result().exit_code(1).error_output("no browser"))
    };
    let queue = queue::fake();
    let fake = mail::fake();
    let mut user = User::find(user_id).await?.expect("the reader");

    match step["kind"].as_str().expect("a kind") {
        "job" => {
            let achievement_ids = step["ids"]
                .as_array()
                .expect("ids")
                .iter()
                .map(|id| id.as_str().expect("an id").parse())
                .collect::<Result<Vec<Uuid>, _>>()?;
            app.job(SendAchievementsEmailJob { user, achievement_ids })
                .await
                .assert_succeeded();
        }
        "visit" => {
            awarder::award_visit_runs(&mut user).await?;
        }
        other => panic!("no step {other}"),
    }

    Ok(json!({
        "pushed": sorted(pushed(&queue).await?),
        "mails": sorted(mails(&fake)),
        "logs": logs(user_id).await?,
        "medals": medals(user_id).await?,
        "cards": cards().await?,
    }))
}

/// PHP's HTML names each picture `<medal>.png`, which Symfony swaps for a generated content ID as
/// it sends; Rust writes the content ID it embeds the picture under.
fn with_rust_content_ids(mut mail: Value) -> Value {
    let reference = Regex::new(r"cid:([a-z0-9_]+(?:\.[0-9]+)?)\.png").expect("a pattern");
    let html = mail["html"].as_str().unwrap_or_default().to_owned();
    mail["html"] = json!(
        reference
            .replace_all(&html, |found: &regex::Captures<'_>| format!(
                "cid:{}",
                AchievementsEmail::content_id(&found[1])
            ))
            .into_owned()
    );

    mail
}

#[laravel::test(app = app)]
async fn the_days_medal_email_goes_out_as_recorded(app: Application) -> laravel::Result<()> {
    let scenarios: Vec<Value> = serde_json::from_str(include_str!("../fixtures/achievements-email.json"))?;
    let (mut compared, mut mailed, mut mismatches) = (0, 0, Vec::new());

    let _disk = storage::fake(DISK)?;
    for (index, scenario) in scenarios.iter().enumerate() {
        // Each reader's cards start undrawn, as the generator's faked disk does.
        storage::disk(DISK)?.delete_directory("achievements").await?;
        let user_id: Uuid = scenario["user"].as_str().expect("a user").parse()?;
        for (number, step) in scenario["steps"].as_array().expect("steps").iter().enumerate() {
            app.travel_to(step["now"].as_str().expect("an instant").parse::<Timestamp>()?);
            restore(&TABLES, &json!(step["sql"])).await?;
            laravel::rate_limit::clear("emails").await?;

            let rust = run_step(&app, user_id, step).await?;
            let recorded_mails: Vec<Value> = step["mails"]
                .as_array()
                .expect("mails")
                .iter()
                .cloned()
                .map(recorded_mail)
                .map(with_rust_content_ids)
                .collect();
            mailed += recorded_mails.len();
            let recorded = json!({
                "pushed": sorted(step["pushed"].as_array().expect("pushed").clone()),
                "mails": sorted(recorded_mails),
                "logs": step["logs"],
                "medals": step["medals"],
                "cards": step["cards"],
            });

            compared += 1;
            if let Some(difference) = first_difference(&format!("scenario {index}, step {number}"), &rust, &recorded) {
                mismatches.push(difference);
            }
        }
    }

    assert!(compared >= 500, "only {compared} steps compared");
    assert!(mailed >= 100, "only {mailed} mails compared");
    assert!(
        mismatches.is_empty(),
        "{} of {compared} steps differ:\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );

    Ok(())
}
