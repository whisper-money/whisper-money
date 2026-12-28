//! The commands that write to a bank's users, replaying `fixtures/bank-notices.json`: from the same
//! rows and the same answer to the confirmation, `banking:notify-outage`,
//! `banking:notify-connect-failure` and `banking:notify-users` must print the same, ask the same,
//! email the same people and leave the same ledger. Then their three mails, rendered in every
//! language.

use std::path::{Path, PathBuf};

use app::mail::bank_notices::{BankConnectFailedEmail, BankNoticeEmail, BankOutageEmail};
use app::models::{BankingConnection, User};
use indexmap::IndexMap;
use laravel::db;
use laravel::mail::{self, MailFake, Mailable};
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::time::{Timestamp, ToSpan};
use serde_json::{Value, json};

use crate::support::{drip_replay, provider_replay::compared};

const FIXTURE: &str = include_str!("../fixtures/bank-notices.json");

const TABLES: [&str; 3] = ["user_mail_logs", "banking_connections", "suppressed_email_addresses"];

fn app_like_the_fixtures() -> Application {
    app::testing::configure()
        .with_env("APP_NAME", "Whisper Money")
        .with_env("APP_URL", "https://app.test")
        .create()
}

fn fixture() -> Value {
    serde_json::from_str(FIXTURE).expect("the fixture parses")
}

fn text(value: &Value) -> &str {
    value.as_str().expect("text")
}

/// The notices the generator wrote, where it wrote them, removed when the test ends.
struct Notices(PathBuf);

impl Notices {
    fn written(fixture: &Value) -> std::io::Result<Self> {
        let directory = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join(text(&fixture["directory"]));
        std::fs::create_dir_all(&directory)?;
        for (name, bodies) in fixture["notices"].as_object().expect("notices") {
            for (locale, body) in bodies.as_object().expect("bodies") {
                std::fs::write(directory.join(format!("{name}.{locale}.md")), text(body))?;
            }
        }

        Ok(Self(directory))
    }
}

impl Drop for Notices {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The command line of a step: its arguments, then its options.
fn command_line(step: &Value) -> Vec<String> {
    let mut line = vec![text(&step["command"]).to_owned()];
    let mut options = Vec::new();
    for (name, value) in step["arguments"].as_object().expect("arguments") {
        match value {
            Value::Bool(_) => options.push(name.clone()),
            value if name.starts_with("--") => options.push(format!("{name}={}", text(value))),
            value => line.push(text(value).to_owned()),
        }
    }
    line.extend(options);

    line
}

/// Every mail of the three queued, as the generator records one.
fn queued(fake: &MailFake) -> Vec<Value> {
    fn of<M: Mailable>(fake: &MailFake, what: impl Fn(&M) -> Value, into: &mut Vec<Value>) {
        for mail in fake.queued::<M>() {
            into.push(json!([mail.to()[0].email(), mail.queue(), what(mail.mailable())]));
        }
    }
    let mut mails = Vec::new();
    of::<BankOutageEmail>(fake, |mail| json!(mail.bank_name), &mut mails);
    of::<BankConnectFailedEmail>(fake, |mail| json!(mail.bank_name), &mut mails);
    of::<BankNoticeEmail>(fake, |mail| json!(mail.notices), &mut mails);

    mails
}

async fn ledger() -> laravel::Result<Value> {
    let lines = db::default_connection()?
        .query(
            "SELECT CAST(JSON_ARRAYAGG(CONCAT_WS('|', user_id, email_type, email_identifier, sent_at)) AS CHAR) \
             FROM user_mail_logs",
        )
        .scalar::<Option<String>>()
        .await?
        .flatten()
        .unwrap_or_else(|| "[]".to_owned());

    Ok(sorted(&serde_json::from_str(&lines)?))
}

fn sorted(lines: &Value) -> Value {
    drip_replay::sorted(lines.as_array().expect("lines").clone())
}

#[laravel::test(app = app_like_the_fixtures)]
async fn the_commands_do_what_was_recorded(app: Application) -> laravel::Result<()> {
    let fixture = fixture();
    let _notices = Notices::written(&fixture)?;
    let start: Timestamp = "2026-12-01T10:20:00Z".parse()?;
    let mut mismatches = Vec::new();
    let mut steps = 0;

    for (number, scenario) in fixture["scenarios"].as_array().expect("scenarios").iter().enumerate() {
        drip_replay::restore(&TABLES, &scenario["sql"]).await?;
        for (index, step) in (0_i64..).zip(scenario["steps"].as_array().expect("steps")) {
            app.travel_to(start + (index * 5).minutes());
            let fake = mail::fake();
            let mut command = app.command_args(command_line(step));
            if let Some(question) = step["asked"].as_str() {
                command = command.expects_confirmation(question, step["answer"] == true);
            }
            let result = command.await;
            // The recording has no output where `--since` is no date, so only that it failed is
            // comparable.
            let output = step["output"].as_str().map(drip_replay::output_lines);
            let rust = json!({
                "exit": result.exit_code(),
                "output": output.as_ref().map(|_| drip_replay::output_lines(result.output())),
                "asked": result.questions(),
                "mails": queued(&fake),
                "ledger": ledger().await?,
            });
            let recorded = json!({
                "exit": step["exit"],
                "output": output,
                "asked": step["asked"].as_str().into_iter().collect::<Vec<_>>(),
                "mails": step["mails"],
                "ledger": sorted(&step["ledger"]),
            });
            let label = format!("{number}.{index} {:?}", command_line(step));
            compared(&label, &rust, &recorded, &mut mismatches);
            steps += 1;
        }
    }

    assert!(steps > 500, "the fixture has steps");
    assert!(
        mismatches.is_empty(),
        "{} of {steps} commands differ:\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );
    Ok(())
}

#[laravel::test(app = app_like_the_fixtures)]
async fn one_odd_recipient_does_not_stop_the_send(app: Application) -> laravel::Result<()> {
    for (email, name) in [
        ("a@example.com", "Ana\nLópez"),
        ("b@", "Ben"),
        ("c@example.com", "Cleo"),
    ] {
        let user = create!(User::factory() { email: email, name: name }).await?;
        create!(BankingConnection::factory() {
            user_id: user.id,
            aspsp_name: "Openbank",
            aspsp_country: "ES",
        })
        .await?;
    }
    let fake = mail::fake();

    app.command("banking:notify-outage Openbank --force")
        .await
        .assert_successful()
        .assert_output_contains("Skipped b@: not a valid email address.")
        .assert_output_contains("Queued 2 email(s) to the 'emails' queue.");

    let to: Vec<String> = fake
        .queued::<BankOutageEmail>()
        .iter()
        .map(|mail| mail.to()[0].email().to_owned())
        .collect();
    assert_eq!(to, ["a@example.com", "c@example.com"]);
    Ok(())
}

#[laravel::test(app = app_like_the_fixtures)]
async fn a_notice_that_is_not_utf_8_is_refused(app: Application) -> laravel::Result<()> {
    let path = std::env::temp_dir().join(format!("latin1-{}.en.md", std::process::id()));
    std::fs::write(&path, b"# Atenci\xf3n\n\nHola")?;
    let result = app
        .command_args([
            "banking:notify-users",
            "Openbank",
            path.to_str().expect("a path"),
            "--force",
        ])
        .await;
    std::fs::remove_file(&path)?;

    result.assert_exit_code(1).assert_output_contains("is not UTF-8.");
    Ok(())
}

#[laravel::test(app = app_like_the_fixtures)]
async fn the_mails_render_as_recorded(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-12-01T10:20:00Z".parse::<Timestamp>()?);
    let fixture = fixture();
    let mut user = User::factory().create().await?;
    let bank_name = text(&fixture["bank"]).to_owned();
    let notices: IndexMap<String, String> = serde_json::from_value(fixture["written"].clone())?;
    let cases = fixture["mails"].as_array().expect("mails");
    let mut mismatches = Vec::new();

    for case in cases {
        update!(user {
            name: text(&fixture["user_name"]),
            locale: Some(text(&case["locale"]).to_owned())
        })
        .await?;
        let (user, bank_name) = (user.clone(), bank_name.clone());
        let email = match text(&case["mail"]) {
            "outage" => mail::render(BankOutageEmail { user, bank_name })?,
            "connect_failed" => mail::render(BankConnectFailedEmail { user, bank_name })?,
            _ => mail::render(BankNoticeEmail {
                user,
                notices: notices.clone(),
            })?,
        };
        let reply_to: Vec<Value> = email
            .reply_to()
            .iter()
            .map(|address| json!([address.email(), address.name()]))
            .collect();
        let rust = json!({
            "subject": email.subject(),
            "reply_to": reply_to,
            "html": drip_replay::normalized(email.html().unwrap_or_default()),
            "text": drip_replay::normalized(email.text().unwrap_or_default()),
        });
        // The generator's libxml writes a no-break space as is (see `drip_replay::recorded_mail`).
        let html = text(&case["html"]).replace('\u{a0}', "&nbsp;");
        let recorded = json!({
            "subject": case["subject"],
            "reply_to": case["reply_to"],
            "html": drip_replay::normalized(&html),
            "text": drip_replay::normalized(text(&case["text"])),
        });
        let label = format!("{} in {}", case["mail"], case["locale"]);
        compared(&label, &rust, &recorded, &mut mismatches);
    }

    assert_eq!(cases.len(), 9);
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
    Ok(())
}
