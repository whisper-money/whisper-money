//! `AdminNewsletterPagesTest`: the list, the editor, saving and deleting drafts, and the gate.

use app::enums::NewsletterStatus;
use app::models::{Newsletter, NewsletterRecipient, User};
use laravel::http::Method;
use laravel::model::create;
use laravel::testing::prelude::*;
use laravel::time::ToSpan;
use serde_json::{Value, json};

use super::{admin, admin_app, draft, form, fresh_newsletter, newsletter_input};

const ROUTES: [(Method, &str); 10] = [
    (Method::GET, "/admin/newsletters"),
    (Method::GET, "/admin/newsletters/create"),
    (Method::POST, "/admin/newsletters"),
    (Method::POST, "/admin/newsletters/preview"),
    (Method::GET, "/admin/newsletters/{id}"),
    (Method::PUT, "/admin/newsletters/{id}"),
    (Method::DELETE, "/admin/newsletters/{id}"),
    (Method::POST, "/admin/newsletters/{id}/test"),
    (Method::POST, "/admin/newsletters/{id}/send"),
    (Method::POST, "/admin/newsletters/{id}/unschedule"),
];

#[laravel::test(app = admin_app)]
async fn a_non_admin_gets_a_404_on_every_newsletter_route(app: Application) -> laravel::Result<()> {
    let newsletter = draft().await?;
    let user = User::factory().create().await?;

    for (method, uri) in ROUTES {
        app.request(method, uri.replace("{id}", &newsletter.id.to_string()))
            .acting_as(&user)
            .json(json!({}))
            .await
            .assert_not_found();
    }

    Ok(())
}

#[laravel::test(app = admin_app)]
async fn a_guest_is_sent_away_and_an_unverified_admin_verifies_first(app: Application) -> laravel::Result<()> {
    app.get("/admin/newsletters").await.assert_redirect();

    let unverified = create!(User::factory() {
        email: "admin@whisper.test",
        email_verified_at: None,
    })
    .await?;
    app.get("/admin/newsletters")
        .acting_as(&unverified)
        .await
        .assert_redirect_to("/email/verify");

    Ok(())
}

#[laravel::test(app = admin_app)]
async fn the_list_shows_every_newsletter_newest_first_with_counts_for_the_sent_ones(
    app: Application,
) -> laravel::Result<()> {
    let now = laravel::now().timestamp();
    let draft = create!(Newsletter::factory() { created_at: Some(now - 48.hours()) }).await?;
    let sent = create!(Newsletter::factory().sent() { created_at: Some(now - 24.hours()) }).await?;
    for _ in 0..3 {
        create!(NewsletterRecipient::factory().sent() { newsletter_id: sent.id }).await?;
    }
    create!(NewsletterRecipient::factory().sent() { newsletter_id: sent.id, opened_at: Some(now) }).await?;
    create!(NewsletterRecipient::factory().failed() { newsletter_id: sent.id }).await?;

    app.get("/admin/newsletters")
        .acting_as(&admin().await?)
        .await
        .assert_ok()
        .assert_inertia()
        .component("admin/newsletters/index")
        .has_count("newsletters", 2)
        .equals("newsletters.0.id", sent.id.to_string())
        .equals("newsletters.0.status", "sent")
        .equals("newsletters.0.recipients_count", 5)
        .equals("newsletters.0.sent_count", 4)
        .equals("newsletters.0.opened_count", 1)
        .equals("newsletters.0.sender_label", "Álvaro y Víctor <hi@whisper.money>")
        .equals("newsletters.1.id", draft.id.to_string())
        .equals("newsletters.1.recipients_count", 0)
        .equals("timezone", "Europe/Madrid")
        .has("pendingIntegrationRequestCount");

    Ok(())
}

#[laravel::test(app = admin_app)]
async fn the_editor_offers_the_configured_senders_the_default_first(app: Application) -> laravel::Result<()> {
    app.get("/admin/newsletters/create")
        .acting_as(&admin().await?)
        .await
        .assert_ok()
        .assert_inertia()
        .component("admin/newsletters/edit")
        .equals("newsletter", Value::Null)
        .equals("defaultSender", "hi")
        .equals("timezone", "Europe/Madrid")
        .equals("confirmationWord", "SEND")
        .equals(
            "senders.0",
            json!({ "key": "hi", "label": "Álvaro y Víctor <hi@whisper.money>" }),
        )
        .has_count("senders", 4)
        .missing("audience");

    Ok(())
}

#[laravel::test(app = admin_app)]
async fn the_audience_is_counted_per_language_only_when_asked_for(app: Application) -> laravel::Result<()> {
    create!(User::factory() { locale: Some("es".to_owned()) }).await?;
    for _ in 0..2 {
        create!(User::factory() { locale: Some("fr".to_owned()) }).await?;
    }
    let newsletter = draft().await?;

    let page = app
        .get(format!("/admin/newsletters/{}", newsletter.id))
        .acting_as(&admin().await?)
        .await
        .assert_inertia();

    page.missing("audience");
    // The admin is a reader too, in English.
    page.reload_only(&["audience"])
        .await
        .equals("audience", json!({ "es": 1, "en": 3 }));

    Ok(())
}

#[laravel::test(app = admin_app)]
async fn the_admin_creates_a_draft(app: Application) -> laravel::Result<()> {
    let response = app
        .post("/admin/newsletters")
        .acting_as(&admin().await?)
        .form(form(&newsletter_input(json!({}))))
        .await;

    let newsletter = Newsletter::query().sole().await?;
    response
        .assert_redirect_to(format!("/admin/newsletters/{}", newsletter.id))
        .assert_session_has("success", "Draft saved.");
    assert_eq!(newsletter.status, NewsletterStatus::Draft);
    assert_eq!(newsletter.subject_en, "News");
    assert_eq!(newsletter.sender, "victor");
    assert_eq!(newsletter.preheader_es.as_deref(), Some("Lo nuevo"));

    Ok(())
}

#[laravel::test(app = admin_app)]
async fn a_draft_needs_both_subjects_and_bodies_and_a_known_sender(app: Application) -> laravel::Result<()> {
    app.post("/admin/newsletters")
        .acting_as(&admin().await?)
        .from("http://localhost/admin/newsletters/create")
        .form(form(&newsletter_input(
            json!({ "subject_es": "", "body_en": "", "sender": "ceo" }),
        )))
        .await
        .assert_redirect_back_with_errors(&["subject_es", "body_en", "sender"]);

    assert_eq!(Newsletter::query().count().await?, 0);

    Ok(())
}

#[laravel::test(app = admin_app)]
async fn a_draft_without_a_sender_is_refused_with_the_other_fields_checked_too(
    app: Application,
) -> laravel::Result<()> {
    let mut input = newsletter_input(json!({ "subject_en": "" }));
    input.as_object_mut().expect("an object").remove("sender");

    app.post("/admin/newsletters")
        .acting_as(&admin().await?)
        .from("http://localhost/admin/newsletters/create")
        .form(form(&input))
        .await
        .assert_redirect_back_with_errors(&["subject_en", "sender"]);

    assert_eq!(Newsletter::query().count().await?, 0);

    Ok(())
}

#[laravel::test(app = admin_app)]
async fn a_preheader_is_optional(app: Application) -> laravel::Result<()> {
    app.post("/admin/newsletters")
        .acting_as(&admin().await?)
        .form(form(&newsletter_input(
            json!({ "preheader_es": null, "preheader_en": null }),
        )))
        .await
        .assert_session_missing("errors");

    assert_eq!(Newsletter::query().sole().await?.preheader_es, None);

    Ok(())
}

#[laravel::test(app = admin_app)]
async fn the_admin_edits_a_draft(app: Application) -> laravel::Result<()> {
    let newsletter = draft().await?;
    let show = format!("http://localhost/admin/newsletters/{}", newsletter.id);

    app.put(format!("/admin/newsletters/{}", newsletter.id))
        .acting_as(&admin().await?)
        .from(&show)
        .form(form(&newsletter_input(json!({ "subject_en": "Edited" }))))
        .await
        .assert_redirect_to(&show)
        .assert_session_has("success", "Draft saved.");

    assert_eq!(fresh_newsletter(newsletter.id).await?.subject_en, "Edited");

    Ok(())
}

#[laravel::test(app = admin_app)]
async fn an_edit_that_leaves_a_preheader_out_keeps_it(app: Application) -> laravel::Result<()> {
    let newsletter = create!(Newsletter::factory() { preheader_es: Some("Antes".to_owned()) }).await?;
    let mut input = newsletter_input(json!({}));
    input.as_object_mut().expect("an object").remove("preheader_es");

    app.put(format!("/admin/newsletters/{}", newsletter.id))
        .acting_as(&admin().await?)
        .form(form(&input))
        .await
        .assert_session_has("success", "Draft saved.");

    let fresh = fresh_newsletter(newsletter.id).await?;
    assert_eq!(fresh.preheader_es.as_deref(), Some("Antes"));
    assert_eq!(fresh.preheader_en.as_deref(), Some("What is new"));

    Ok(())
}

#[laravel::test(app = admin_app)]
async fn only_a_draft_can_be_edited_or_deleted(app: Application) -> laravel::Result<()> {
    let admin = admin().await?;
    let newsletters = [
        create!(Newsletter::factory().scheduled(None) { subject_en: "Original" }).await?,
        create!(Newsletter::factory().sending() { subject_en: "Original" }).await?,
        create!(Newsletter::factory().sent() { subject_en: "Original" }).await?,
    ];

    for newsletter in newsletters {
        let url = format!("/admin/newsletters/{}", newsletter.id);
        app.put(&url)
            .acting_as(&admin)
            .form(form(&newsletter_input(json!({ "subject_en": "Edited" }))))
            .await
            .assert_session_has("error", "Only a draft can be edited.");
        app.delete(&url)
            .acting_as(&admin)
            .await
            .assert_session_has("error", "Only a draft can be deleted.");

        assert_eq!(fresh_newsletter(newsletter.id).await?.subject_en, "Original");
    }

    Ok(())
}

#[laravel::test(app = admin_app)]
async fn the_admin_deletes_a_draft(app: Application) -> laravel::Result<()> {
    let newsletter = draft().await?;

    app.delete(format!("/admin/newsletters/{}", newsletter.id))
        .acting_as(&admin().await?)
        .await
        .assert_redirect_to("/admin/newsletters")
        .assert_session_has("success", "Draft deleted.");

    assert!(Newsletter::find(newsletter.id).await?.is_none());

    Ok(())
}

#[laravel::test(app = admin_app)]
async fn an_unknown_newsletter_is_a_404(app: Application) -> laravel::Result<()> {
    app.get(format!("/admin/newsletters/{}", laravel::str::uuid()))
        .acting_as(&admin().await?)
        .await
        .assert_not_found();

    Ok(())
}

#[laravel::test(app = admin_app)]
async fn a_draft_opens_in_the_editor_and_anything_else_read_only(app: Application) -> laravel::Result<()> {
    let admin = admin().await?;
    let cases = [
        (draft().await?, "admin/newsletters/edit"),
        (
            Newsletter::factory().scheduled(None).create().await?,
            "admin/newsletters/show",
        ),
        (
            Newsletter::factory().sending().create().await?,
            "admin/newsletters/show",
        ),
        (Newsletter::factory().sent().create().await?, "admin/newsletters/show"),
    ];

    for (newsletter, component) in cases {
        app.get(format!("/admin/newsletters/{}", newsletter.id))
            .acting_as(&admin)
            .await
            .assert_ok()
            .assert_inertia()
            .component(component);
    }

    Ok(())
}

#[laravel::test(app = admin_app)]
async fn a_scheduled_newsletter_shows_both_rendered_versions_with_no_live_unsubscribe_link_and_no_stats_yet(
    app: Application,
) -> laravel::Result<()> {
    let newsletter = Newsletter::factory().scheduled(None).create().await?;

    app.get(format!("/admin/newsletters/{}", newsletter.id))
        .acting_as(&admin().await?)
        .await
        .assert_inertia()
        .equals("stats", Value::Null)
        .equals("newsletter.status", "scheduled")
        .satisfies("previews.es", |html: String| {
            html.contains("Hola,") && !html.contains("unsubscribe/marketing")
        })
        .satisfies("previews.en", |html: String| {
            html.contains("Hi,") && !html.contains("unsubscribe/marketing")
        });

    Ok(())
}

#[laravel::test(app = admin_app)]
async fn the_page_of_one_going_out_renders_its_previews_once_and_polls_only_its_stats(
    app: Application,
) -> laravel::Result<()> {
    let newsletter = Newsletter::factory().sent().create().await?;

    let page = app
        .get(format!("/admin/newsletters/{}", newsletter.id))
        .acting_as(&admin().await?)
        .await
        .assert_inertia();

    page.satisfies("previews.es", |html: String| html.contains("Hola,"))
        .has("stats.total");
    // `usePoll(…, { only: ['newsletter', 'stats'] })`: the previews stay as the client has them.
    page.reload_only(&["newsletter", "stats"])
        .await
        .has("stats.total")
        .has("newsletter.id")
        .missing("previews");

    Ok(())
}
