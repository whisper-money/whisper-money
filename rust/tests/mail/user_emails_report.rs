//! `email:user-emails-report`, ported from `tests/Feature/Console/SendUserEmailsReportCommandTest.php`,
//! and against PHP's over random sets of users (`fixtures/user-emails-report-by-php.php`).

use app::mail::UserEmailsReportEmail;
use app::models::User;
use laravel::mail;
use laravel::model::create;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

use crate::support::drip_replay::{normalized, output_lines, restore};
use crate::support::first_difference;

/// The same string the generator parses.
const RECIPIENTS: &str = " owner-one@example.com , ,owner-two@example.com";

fn with_owners() -> Application {
    app::testing::configure()
        .with_env("APP_NAME", "Whisper Money")
        .with_env("APP_URL", "https://app.test")
        .with_env("REPORT_RECIPIENTS", RECIPIENTS)
        .create()
}

fn without_owners() -> Application {
    app::testing::configure()
        .with_env("APP_NAME", "Whisper Money")
        .with_env("APP_URL", "https://app.test")
        .create()
}

async fn replay(app: &Application, configured: bool) -> laravel::Result<()> {
    let cases: Vec<Value> = serde_json::from_str(include_str!("../fixtures/user-emails-report-by-php.json"))?;
    let (mut compared, mut mismatches) = (0, Vec::new());

    for (index, case) in cases.iter().enumerate() {
        if case["configured"] != configured {
            continue;
        }
        app.travel_to(case["now"].as_str().expect("an instant").parse::<Timestamp>()?);
        restore(&["users"], &case["sql"]).await?;
        let fake = mail::fake();

        let result = app.command("email:user-emails-report").await;
        let mails: Vec<Value> = fake
            .sent::<UserEmailsReportEmail>()
            .iter()
            .map(|sent| {
                let report = sent.mailable();
                json!({
                    "to": sent.to().iter().map(|to| to.email().to_owned()).collect::<Vec<_>>(),
                    "subject": sent.subject(),
                    "html": normalized(sent.html().unwrap_or_default()),
                    "text": normalized(sent.text().unwrap_or_default()),
                    "csv": report.csv,
                    "file_name": report.file_name,
                    "attachments": sent
                        .attachments()
                        .iter()
                        .map(|attachment| json!([attachment.file_name(), attachment.mime_type()]))
                        .collect::<Vec<_>>(),
                })
            })
            .collect();
        let rust = json!({
            "exit": result.exit_code(),
            "output": output_lines(&format!("{}{}", result.error_output(), result.output())),
            "mails": mails,
        });
        let php_mails: Vec<Value> = case["mails"]
            .as_array()
            .expect("mails")
            .iter()
            .map(|mail| {
                let mut mail = mail.clone();
                mail["html"] = json!(normalized(mail["html"].as_str().unwrap_or_default()));
                mail["text"] = json!(normalized(mail["text"].as_str().unwrap_or_default()));
                mail["attachments"] = json!([[mail["file_name"], "text/csv"]]);
                mail
            })
            .collect();
        let php = json!({
            "exit": case["exit"],
            "output": output_lines(case["output"].as_str().unwrap_or_default()),
            "mails": php_mails,
        });

        compared += 1;
        if let Some(difference) = first_difference(&format!("case {index}"), &rust, &php) {
            mismatches.push(difference);
        }
    }

    assert!(compared >= 5, "only {compared} cases compared");
    assert!(
        mismatches.is_empty(),
        "{} of {compared} cases differ:\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );

    Ok(())
}

#[laravel::test(app = with_owners)]
async fn the_user_emails_report_goes_out_as_php_sends_it(app: Application) -> laravel::Result<()> {
    replay(&app, true).await
}

#[laravel::test(app = without_owners)]
async fn the_user_emails_report_fails_as_php_does_without_owners(app: Application) -> laravel::Result<()> {
    replay(&app, false).await
}

#[laravel::test(app = with_owners)]
async fn command_emails_a_csv_with_every_non_deleted_user_email(app: Application) -> laravel::Result<()> {
    let fake = mail::fake();
    let yesterday = laravel::now().timestamp().saturating_sub(24.hours())?;
    create!(User::factory() { email: "first@example.com", created_at: yesterday }).await?;
    create!(User::factory() { email: "second@example.com" }).await?;
    create!(User::factory() { email: "deleted@example.com", deleted_at: Some(laravel::now().timestamp()) }).await?;

    app.command("email:user-emails-report")
        .await
        .assert_successful()
        .assert_error_output_contains("Sent 2 user email(s)");

    let sent = fake.sent::<UserEmailsReportEmail>();
    assert_eq!(sent.len(), 1);
    let report = sent[0].mailable();
    assert_eq!(report.csv, "email\nfirst@example.com\nsecond@example.com\n");
    assert_eq!(report.user_count, 2);
    assert_eq!(report.file_name, format!("user-emails-{}.csv", laravel::now().date()));
    let to: Vec<&str> = sent[0].to().iter().map(|to| to.email()).collect();
    assert_eq!(to, ["owner-one@example.com", "owner-two@example.com"]);
    let attachments: Vec<_> = sent[0]
        .attachments()
        .iter()
        .map(|attachment| (attachment.file_name(), attachment.mime_type()))
        .collect();
    assert_eq!(attachments, [(report.file_name.as_str(), "text/csv")]);

    Ok(())
}

#[laravel::test(app = with_owners)]
async fn command_still_sends_the_report_when_there_are_no_users(app: Application) -> laravel::Result<()> {
    let fake = mail::fake();

    app.command("email:user-emails-report")
        .await
        .assert_successful()
        .assert_error_output_contains("Sent 0 user email(s)");

    let sent = fake.sent::<UserEmailsReportEmail>();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].mailable().user_count, 0);
    assert_eq!(sent[0].mailable().csv, "email\n");

    Ok(())
}

#[laravel::test(app = without_owners)]
async fn command_fails_loudly_when_no_recipients_are_configured(app: Application) -> laravel::Result<()> {
    let fake = mail::fake();
    create!(User::factory() {}).await?;

    app.command("email:user-emails-report")
        .await
        .assert_exit_code(1)
        .assert_error_output_contains("REPORT_RECIPIENTS is not configured.");

    fake.assert_nothing_sent();

    Ok(())
}
