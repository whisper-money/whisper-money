//! `DraftNewsletterCommandTest` and `SendScheduledNewslettersCommandTest`.

use app::enums::NewsletterStatus;
use app::jobs::newsletters::DispatchNewsletterJob;
use app::models::Newsletter;
use laravel::mail;
use laravel::queue;
use laravel::testing::prelude::*;
use laravel::time::{Timestamp, ToSpan};
use serde_json::{Value, json};

use super::fresh_newsletter;

fn draft_content(overrides: Value) -> Value {
    let mut content = json!({
        "subject_es": "Tu presupuesto falla por esto",
        "subject_en": "This is why your budget fails",
        "preheader_es": "Por qué ocurre",
        "preheader_en": "Why it happens",
        "body_es": "Hola {name},\n\n**Más de 400 de diferencia.**",
        "body_en": "Hi {name},\n\n**More than $400 off.**",
    });
    if let (Some(content), Some(overrides)) = (content.as_object_mut(), overrides.as_object()) {
        content.extend(overrides.clone());
    }
    content
}

/// The JSON written to a file of its own, its path returned.
fn json_file(content: &Value) -> String {
    let path = std::env::temp_dir().join(format!("newsletter-{}.json", laravel::str::uuid()));
    std::fs::write(&path, content.to_string()).expect("a writable temp dir");
    path.to_string_lossy().into_owned()
}

#[laravel::test]
async fn creates_a_draft_with_the_default_sender_and_sends_nothing(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let fake = mail::fake();

    let result = app
        .command(&format!("newsletters:draft {}", json_file(&draft_content(json!({})))))
        .await;

    result.assert_successful();
    assert!(
        result.error_output().contains("Created draft"),
        "{}",
        result.error_output()
    );
    let newsletters = Newsletter::query().get().await?;
    assert_eq!(newsletters.len(), 1);
    let newsletter = &newsletters[0];
    assert_eq!(newsletter.status, NewsletterStatus::Draft);
    assert_eq!(newsletter.sender, "hi");
    assert_eq!(newsletter.subject_es, "Tu presupuesto falla por esto");
    assert_eq!(newsletter.body_en, "Hi {name},\n\n**More than $400 off.**");
    assert_eq!(newsletter.scheduled_at, None);
    assert!(queue.pushed::<DispatchNewsletterJob>().is_empty());
    fake.assert_nothing_sent();

    Ok(())
}

#[laravel::test]
async fn takes_a_sender_from_the_closed_list(app: Application) -> laravel::Result<()> {
    app.command(&format!(
        "newsletters:draft {}",
        json_file(&draft_content(json!({"sender": "victor"})))
    ))
    .await
    .assert_successful();

    assert_eq!(Newsletter::query().first().await?.expect("the draft").sender, "victor");

    Ok(())
}

#[laravel::test]
async fn rejects_invalid_content_and_saves_nothing(app: Application) -> laravel::Result<()> {
    for (content, error) in [
        (draft_content(json!({"body_en": null})), "body en"),
        (draft_content(json!({"sender": "ceo"})), "sender"),
        (json!([1, 2]), "must be an object"),
    ] {
        let result = app.command(&format!("newsletters:draft {}", json_file(&content))).await;

        result.assert_failed();
        let output = format!("{}{}", result.output(), result.error_output());
        assert!(output.contains(error), "{error}: {output}");
    }
    assert_eq!(Newsletter::query().count().await?, 0);

    Ok(())
}

#[laravel::test]
async fn rejects_a_file_that_is_not_json(app: Application) -> laravel::Result<()> {
    let path = std::env::temp_dir().join(format!("newsletter-{}.json", laravel::str::uuid()));
    std::fs::write(&path, "not json")?;

    let result = app
        .command(&format!("newsletters:draft {}", path.to_string_lossy()))
        .await;

    result.assert_failed();
    assert!(format!("{}{}", result.output(), result.error_output()).contains("Invalid JSON"));

    Ok(())
}

#[laravel::test]
async fn updates_an_existing_draft(app: Application) -> laravel::Result<()> {
    let draft = super::draft().await?;

    let result = app
        .command(&format!(
            "newsletters:draft {} --id={}",
            json_file(&draft_content(json!({"subject_es": "Nuevo asunto"}))),
            draft.id
        ))
        .await;

    result.assert_successful();
    assert!(result.error_output().contains("Updated draft"));
    assert_eq!(fresh_newsletter(draft.id).await?.subject_es, "Nuevo asunto");
    assert_eq!(Newsletter::query().count().await?, 1);

    Ok(())
}

// `validated()` holds only the keys the JSON has: an update keeps a preheader it leaves out, and
// clears one it sets to null.
#[laravel::test]
async fn keeps_the_preheaders_an_update_leaves_out(app: Application) -> laravel::Result<()> {
    let draft = super::draft().await?;
    let mut content = draft_content(json!({"preheader_en": null}));
    content.as_object_mut().map(|content| content.remove("preheader_es"));

    app.command(&format!("newsletters:draft {} --id={}", json_file(&content), draft.id))
        .await
        .assert_successful();

    let fresh = fresh_newsletter(draft.id).await?;
    assert_eq!(fresh.preheader_es, draft.preheader_es);
    assert!(draft.preheader_es.is_some());
    assert_eq!(fresh.preheader_en, None);

    Ok(())
}

// As `json_decode` reads them: `{}` is an empty array, so a missing field; a file that isn't
// UTF-8 is its own error; `--id=0` is no id at all.
#[laravel::test]
async fn reads_the_json_as_php_decodes_it(app: Application) -> laravel::Result<()> {
    let empty = app
        .command(&format!(
            "newsletters:draft {}",
            json_file(&draft_content(json!({"body_es": {}})))
        ))
        .await;
    empty.assert_failed();
    assert!(empty.error_output().contains("The body es field is required."));

    let latin1 = std::env::temp_dir().join(format!("newsletter-{}.json", laravel::str::uuid()));
    std::fs::write(&latin1, b"{\"subject_es\": \"Caf\xe9\"}")?;
    let malformed = app
        .command(&format!("newsletters:draft {}", latin1.to_string_lossy()))
        .await;
    malformed.assert_failed();
    assert!(
        malformed
            .error_output()
            .contains("Invalid JSON: Malformed UTF-8 characters, possibly incorrectly encoded")
    );

    let created = app
        .command(&format!(
            "newsletters:draft {} --id=0",
            json_file(&draft_content(json!({})))
        ))
        .await;
    created.assert_successful();
    assert!(created.error_output().contains("Created draft"));
    assert_eq!(Newsletter::query().count().await?, 1);

    Ok(())
}

#[laravel::test]
async fn never_touches_a_newsletter_that_is_no_longer_a_draft(app: Application) -> laravel::Result<()> {
    for state in ["scheduled", "sending", "sent"] {
        let newsletter = match state {
            "scheduled" => Newsletter::factory().scheduled(None).create().await?,
            "sending" => Newsletter::factory().sending().create().await?,
            _ => Newsletter::factory().sent().create().await?,
        };

        let result = app
            .command(&format!(
                "newsletters:draft {} --id={}",
                json_file(&draft_content(json!({"subject_es": "Cambiado"}))),
                newsletter.id
            ))
            .await;

        result.assert_failed();
        let output = format!("{}{}", result.output(), result.error_output());
        assert!(
            output.contains("Only an existing draft can be updated."),
            "{state}: {output}"
        );
        assert_eq!(fresh_newsletter(newsletter.id).await?.subject_es, newsletter.subject_es);
    }

    Ok(())
}

fn minutes_from_now(minutes: i64) -> Timestamp {
    laravel::now()
        .timestamp()
        .checked_add(minutes.minutes())
        .expect("a representable time")
}

#[laravel::test]
async fn sends_only_the_scheduled_newsletters_that_are_due(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let due = Newsletter::factory()
        .scheduled(Some(minutes_from_now(-1)))
        .create()
        .await?;
    let later = Newsletter::factory()
        .scheduled(Some(minutes_from_now(60)))
        .create()
        .await?;
    let draft = super::draft().await?;
    let sent = laravel::model::create!(Newsletter::factory().sent() { scheduled_at: Some(minutes_from_now(-24 * 60)) })
        .await?;

    app.command("newsletters:send-scheduled").await.assert_successful();

    let pushed = queue.pushed::<DispatchNewsletterJob>();
    assert_eq!(pushed.len(), 1);
    assert_eq!(pushed[0].job().newsletter.id, due.id);
    assert_eq!(fresh_newsletter(due.id).await?.status, NewsletterStatus::Sending);
    assert_eq!(fresh_newsletter(later.id).await?.status, NewsletterStatus::Scheduled);
    assert_eq!(fresh_newsletter(draft.id).await?.status, NewsletterStatus::Draft);
    assert_eq!(fresh_newsletter(sent.id).await?.status, NewsletterStatus::Sent);

    Ok(())
}

#[laravel::test]
async fn does_not_send_a_due_newsletter_twice_when_it_runs_again(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    Newsletter::factory()
        .scheduled(Some(minutes_from_now(-1)))
        .create()
        .await?;

    app.command("newsletters:send-scheduled").await.assert_successful();
    app.command("newsletters:send-scheduled").await.assert_successful();

    assert_eq!(queue.pushed::<DispatchNewsletterJob>().len(), 1);

    Ok(())
}

// `schedule:list` doesn't show the overlap lock: `console.rs` sets it next to the entry.
#[laravel::test]
async fn runs_every_minute_without_overlapping(app: Application) -> laravel::Result<()> {
    let listed = app.command("schedule:list").await;
    listed.assert_successful();
    let line = listed
        .output()
        .lines()
        .find(|line| line.contains("newsletters:send-scheduled"))
        .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "));
    assert!(
        line.as_deref()
            .is_some_and(|line| line.starts_with("newsletters:send-scheduled * * * * *")),
        "newsletters:send-scheduled isn't scheduled every minute: {line:?}"
    );

    Ok(())
}
