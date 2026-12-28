//! `App\Http\Controllers\Admin\NewsletterController`: writing newsletters. Only a draft can be
//! changed or deleted; a scheduled, sending or sent one opens read-only. Sending lives in
//! [`super::newsletter_delivery`].

use std::collections::HashMap;

use laravel::db::{self, FromRow, col};
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::validation::{Rule, Rules, Sometimes, ValidatesRequest};
use serde_json::{Value, json};

use super::newsletter_delivery::{TIMEZONE, confirmation_word};
use super::newsletter_views::{previews, stats};
use crate::config::mail::{DEFAULT_NEWSLETTER_SENDER, NewsletterSenders};
use crate::enums::NewsletterStatus;
use crate::http::redirects::back;
use crate::locale::translate;
use crate::models::Newsletter;
use crate::models::model_date::iso8601;
use crate::services::newsletters::{self, DraftFields};

/// `SaveNewsletterRequest`: both subjects and bodies, optional preheaders and a configured sender.
/// A preheader the input leaves out is kept as it was, as `validated()` leaves it out of the
/// update. The required fields are `Option`s so a form missing one still decodes and the other
/// fields are checked too: PHP reports every field at once.
// @parity form-request:App\Http\Requests\SaveNewsletterRequest
#[laravel::input]
pub struct SaveNewsletter {
    #[validate(required, max_length(255))]
    subject_es: Option<String>,
    #[validate(required, max_length(255))]
    subject_en: Option<String>,
    #[validate(max_length(255))]
    preheader_es: Sometimes<Option<String>>,
    #[validate(max_length(255))]
    preheader_en: Sometimes<Option<String>>,
    #[validate(required, max_length(100000))]
    body_es: Option<String>,
    #[validate(required, max_length(100000))]
    body_en: Option<String>,
    #[validate(required)]
    sender: Option<String>,
}

impl ValidatesRequest for SaveNewsletter {
    async fn authorize(_request: &Request) -> laravel::Result<bool> {
        Ok(true)
    }

    async fn rules(&self, _request: &Request, rules: Rules) -> laravel::Result<Rules> {
        Ok(with_known_sender(rules))
    }
}

/// The `sender` rule both forms share: one of the configured senders' keys.
pub(super) fn with_known_sender(rules: Rules) -> Rules {
    rules.field("sender", [Rule::one_of(NewsletterSenders::keys())])
}

impl SaveNewsletter {
    fn into_fields(self) -> DraftFields {
        DraftFields {
            subject_es: self.subject_es.unwrap_or_default(),
            subject_en: self.subject_en.unwrap_or_default(),
            preheader_es: self.preheader_es.present().cloned(),
            preheader_en: self.preheader_en.present().cloned(),
            body_es: self.body_es.unwrap_or_default(),
            body_en: self.body_en.unwrap_or_default(),
            sender: self.sender.unwrap_or_default(),
        }
    }
}

/// Every newsletter, newest first, with a short count for the sent ones.
// @parity route:GET /admin/newsletters
// @parity inertia:admin/newsletters/index
pub async fn index() -> laravel::Result<Page> {
    let list = Newsletter::query()
        .order_by(Newsletter::created_at.desc())
        .get()
        .await?;
    let counts = recipient_counts(&list.iter().map(|newsletter| newsletter.id).collect::<Vec<_>>()).await?;
    let rows = list
        .iter()
        .map(|newsletter| {
            let count = counts.get(&newsletter.id);
            let mut row = essentials(newsletter);
            row["created_at"] = json!(newsletter.created_at.map(iso8601));
            row["recipients_count"] = json!(count.map_or(0, |count| count.recipients));
            row["sent_count"] = json!(count.map_or(0, |count| count.sent));
            row["opened_count"] = json!(count.map_or(0, |count| count.opened));
            row
        })
        .collect::<Vec<_>>();

    Ok(inertia::render(
        "admin/newsletters/index",
        props! {
            newsletters => rows,
            timezone => TIMEZONE,
        },
    ))
}

// @parity route:GET /admin/newsletters/create
pub async fn create() -> laravel::Result<Page> {
    Ok(editor(None))
}

// @parity route:POST /admin/newsletters
pub async fn store(Valid(form): Valid<SaveNewsletter>) -> laravel::Result<Redirect> {
    let newsletter = newsletters::save_draft(None, &form.into_fields())
        .await?
        .ok_or_else(|| laravel::Error::msg("A new draft is always saved."))?;

    Ok(to_show(newsletter.id).with("success", translate("Draft saved.")))
}

/// The editor for a draft; the read-only page, with its stats once it is going out, for
/// everything else.
// @parity route:GET /admin/newsletters/{newsletter}
// @parity inertia:admin/newsletters/show
pub async fn show(newsletter: Newsletter) -> laravel::Result<Page> {
    if newsletter.status.is_editable() {
        return Ok(editor(Some(&newsletter)));
    }

    let is_out = matches!(newsletter.status, NewsletterStatus::Sending | NewsletterStatus::Sent);
    let stats = if is_out { Some(stats(&newsletter).await?) } else { None };
    let detail = detail(&newsletter);

    Ok(inertia::render(
        "admin/newsletters/show",
        props! {
            newsletter => detail,
            // Lazy: the page polls `stats` while copies go out, and rendering both emails on every
            // poll would be thrown away.
            previews => inertia::lazy(async move || previews(&newsletter)),
            stats => stats,
            timezone => TIMEZONE,
        },
    ))
}

/// Saves only while the newsletter is still a draft, checked in the UPDATE itself so a schedule or
/// send that lands first is never overwritten.
// @parity route:PUT /admin/newsletters/{newsletter}
pub async fn update(newsletter: Newsletter, request: Request) -> laravel::Result<Redirect> {
    let form = request.validate::<SaveNewsletter>().await?;
    let saved = newsletters::save_draft(Some(&newsletter.id.to_string()), &form.into_fields()).await?;
    if saved.is_none() {
        return Ok(back(&request).with("error", translate("Only a draft can be edited.")));
    }

    Ok(back(&request).with("success", translate("Draft saved.")))
}

// @parity route:DELETE /admin/newsletters/{newsletter}
pub async fn destroy(newsletter: Newsletter, request: Request) -> laravel::Result<Redirect> {
    let deleted = Newsletter::query()
        .filter(Newsletter::id.eq(newsletter.id) & Newsletter::status.eq(NewsletterStatus::Draft))
        .delete()
        .await?;
    if deleted == 0 {
        return Ok(back(&request).with("error", translate("Only a draft can be deleted.")));
    }

    Ok(Redirect::to(laravel::url::to("/admin/newsletters")).with("success", translate("Draft deleted.")))
}

// @parity inertia:admin/newsletters/edit
fn editor(newsletter: Option<&Newsletter>) -> Page {
    let senders = NewsletterSenders::keys()
        .into_iter()
        .map(|key| json!({ "key": key, "label": sender_label(key) }))
        .collect::<Vec<_>>();

    inertia::render(
        "admin/newsletters/edit",
        props! {
            newsletter => newsletter.map(detail),
            senders => senders,
            defaultSender => DEFAULT_NEWSLETTER_SENDER,
            timezone => TIMEZONE,
            confirmationWord => confirmation_word(),
            // Counted when the send dialog opens, not on every page load.
            audience => inertia::optional(async || {
                let counts = newsletters::audience_count_by_locale().await?;
                Ok::<_, laravel::Error>(counts.into_iter().collect::<HashMap<_, _>>())
            }),
        },
    )
}

/// The newsletter with every field the editor and the read-only page show
/// (`AdminNewsletterRow::detail`).
fn detail(newsletter: &Newsletter) -> Value {
    let mut row = essentials(newsletter);
    row["preheader_es"] = json!(newsletter.preheader_es);
    row["preheader_en"] = json!(newsletter.preheader_en);
    row["body_es"] = json!(newsletter.body_es);
    row["body_en"] = json!(newsletter.body_en);
    row
}

fn essentials(newsletter: &Newsletter) -> Value {
    json!({
        "id": newsletter.id,
        "subject_es": newsletter.subject_es,
        "subject_en": newsletter.subject_en,
        "sender": newsletter.sender,
        "sender_label": sender_label(&newsletter.sender),
        "status": newsletter.status.as_str(),
        "scheduled_at": newsletter.scheduled_at.map(iso8601),
        "sent_at": newsletter.sent_at.map(iso8601),
    })
}

/// `Name <address>`, as the editor's sender picker and the list show a sender.
fn sender_label(key: &str) -> String {
    let sender = NewsletterSenders::find(key);

    format!("{} <{}>", sender.name, sender.address)
}

#[derive(FromRow)]
struct RecipientCounts {
    newsletter_id: Uuid,
    recipients: i64,
    sent: i64,
    opened: i64,
}

/// Each newsletter's recipient, sent and opened counts, in one grouped query for the whole list.
async fn recipient_counts(ids: &[Uuid]) -> laravel::Result<HashMap<Uuid, RecipientCounts>> {
    if ids.is_empty() {
        return Ok(HashMap::new());
    }

    let rows = db::table("newsletter_recipients")
        .filter(col("newsletter_id").is_in(ids.to_vec()))
        .select((
            "newsletter_id",
            db::raw!("count(*)").alias("recipients"),
            db::raw!("count(case when status = 'sent' then 1 end)").alias("sent"),
            db::raw!("count(opened_at)").alias("opened"),
        ))
        .group_by(["newsletter_id"])
        .get::<RecipientCounts>()
        .await?;

    Ok(rows.into_iter().map(|row| (row.newsletter_id, row)).collect())
}

/// The named route, never `back()`: behind a proxy the previous URL resolves to the app's internal
/// host.
pub(super) fn to_show(id: Uuid) -> Redirect {
    Redirect::to(laravel::url::to(&format!("/admin/newsletters/{id}")))
}
