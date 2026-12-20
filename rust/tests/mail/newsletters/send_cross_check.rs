//! Every case of `fixtures/newsletter-sends-by-php.json` sent again here: from the same tables, the
//! same audience per language, the same copies written and jobs queued by the fan-out, and, after
//! the same readers left, opted out or bounced, the same mails sent and the copies and newsletter
//! left as PHP left them. Recipient ids are each side's own, so copies are matched by reader.

use std::sync::LazyLock;

use app::jobs::newsletters::SendNewsletterJob;
use app::mail::NewsletterMail;
use app::models::{Newsletter, NewsletterRecipient};
use app::services::newsletters;
use laravel::db;
use laravel::mail;
use laravel::queue;
use laravel::rate_limit;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::support::drip_replay::restore;
use crate::support::first_difference;

/// The tables a case starts from, as the generator lists them.
const TABLES: [&str; 5] = [
    "users",
    "user_settings",
    "suppressed_email_addresses",
    "newsletters",
    "newsletter_recipients",
];

#[derive(Deserialize)]
struct Case {
    before: Value,
    afterwards: Vec<String>,
    newsletter: Uuid,
    audience: Value,
    queued: usize,
    recipients: Value,
    mails: Value,
    status: String,
    sent_at: Option<String>,
}

static CASES: LazyLock<Vec<Case>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../fixtures/newsletter-sends-by-php.json")).expect("the fixture")
});

fn app() -> Application {
    app::testing::configure()
        .with_env("APP_NAME", "Whisper Money")
        .with_env("APP_URL", "https://app.test")
        .create()
}

fn column(timestamp: Option<Timestamp>) -> Option<String> {
    timestamp.map(|timestamp| timestamp.strftime("%Y-%m-%d %H:%M:%S").to_string())
}

async fn recipients(queued: &[Uuid]) -> laravel::Result<Value> {
    let rows = NewsletterRecipient::query()
        .order_by(NewsletterRecipient::user_id)
        .get()
        .await?;

    Ok(rows
        .into_iter()
        .map(|recipient| {
            json!({
                "user_id": recipient.user_id,
                "locale": recipient.locale,
                "status": recipient.status.as_str(),
                "sent_at": column(recipient.sent_at),
                "queued": queued.contains(&recipient.id),
            })
        })
        .collect())
}

fn mails(fake: &mail::MailFake) -> Value {
    let mut mails: Vec<Value> = fake
        .sent::<NewsletterMail>()
        .iter()
        .map(|sent| {
            let mail = sent.mailable();
            json!({
                "to": sent.to().iter().map(|to| json!([to.email(), to.name().unwrap_or_default()])).collect::<Vec<_>>(),
                "locale": mail.locale,
                "subject": sent.subject(),
                "reader": mail.recipient.and(mail.user.as_ref().map(|user| user.id)),
            })
        })
        .collect();
    mails.sort_by_key(|mail| mail["reader"].as_str().unwrap_or_default().to_owned());

    Value::Array(mails)
}

async fn replay(app: &Application, case: &Case) -> laravel::Result<Value> {
    restore(&TABLES, &case.before).await?;
    let [(es_key, es), (en_key, en)] = newsletters::audience_count_by_locale().await?;
    let audience = json!({ es_key: es, en_key: en });

    let pushed = queue::fake().only::<SendNewsletterJob>();
    newsletters::dispatch(case.newsletter).await?;
    let mut queued: Vec<Uuid> = pushed
        .pushed::<SendNewsletterJob>()
        .iter()
        .map(|pushed| pushed.job().recipient_id)
        .collect();
    queued.sort();

    for statement in &case.afterwards {
        db::default_connection()?
            .query(db::AssertSqlSafe(statement.clone()))
            .unprepared()
            .await?;
    }

    let fake = mail::fake();
    for recipient_id in &queued {
        // The generator calls `handle()`, past the `emails` limiter; the clock here stands still.
        rate_limit::clear("emails").await?;
        app.job(SendNewsletterJob {
            recipient_id: *recipient_id,
        })
        .await
        .assert_succeeded();
    }

    let newsletter = Newsletter::find(case.newsletter).await?.expect("the newsletter");

    Ok(json!({
        "audience": audience,
        "queued": queued.len(),
        "recipients": recipients(&queued).await?,
        "mails": mails(&fake),
        "status": newsletter.status.as_str(),
        "sent_at": column(newsletter.sent_at),
    }))
}

#[laravel::test(app = app)]
async fn newsletters_reach_the_readers_php_reaches(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-12-20T12:00:00Z".parse::<Timestamp>()?);

    let mut mismatches = Vec::new();
    for (index, case) in CASES.iter().enumerate() {
        let expected = json!({
            "audience": case.audience,
            "queued": case.queued,
            "recipients": case.recipients,
            "mails": case.mails,
            "status": case.status,
            "sent_at": case.sent_at,
        });
        let sent = replay(&app, case).await?;
        if let Some(difference) = first_difference(&format!("case {index}"), &sent, &expected) {
            mismatches.push(difference);
        }
    }

    assert!(
        mismatches.is_empty(),
        "{} of {} cases differ:\n{}",
        mismatches.len(),
        CASES.len(),
        mismatches.join("\n")
    );

    Ok(())
}
