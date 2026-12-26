//! `App\Http\Controllers\Admin\NewsletterDeliveryController`: everything that gets a newsletter
//! out of the editor. The live preview, the test send, sending or scheduling it, and taking a
//! schedule back. The rules on who can move where are [`newsletters`]'; this only turns their
//! refusals into messages.

use laravel::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::DateTime;
use laravel::time::tz::{AmbiguousOffset, TimeZone};
use laravel::validation::{InvalidInput, Rules, ValidatesRequest, invalid};
use serde_json::{Map, Value};

use super::newsletter_views::previews;
use super::newsletters::{to_show, with_known_sender};
use crate::http::redirects::back;
use crate::locale::translate;
use crate::models::{Newsletter, NewsletterTexts, User};
use crate::services::newsletters::{self, Refusal, TestRecipient};
use crate::support::php_str;

/// The zone the admin picks a send time in.
pub const TIMEZONE: &str = "Europe/Madrid";

/// What an `<input type="datetime-local">` sends: PHP's `Y-m-d\TH:i`.
const DATETIME_FORMAT: &str = "%Y-%m-%dT%H:%M";

/// The word the admin types to confirm a send, in their language: a deliberate act.
pub fn confirmation_word() -> String {
    translate("SEND")
}

/// `PreviewNewsletterRequest`: the draft as the editor holds it, every field optional but the
/// sender.
// @parity form-request:App\Http\Requests\PreviewNewsletterRequest
#[laravel::input]
pub struct PreviewNewsletter {
    #[validate(max_length(255))]
    subject_es: Option<String>,
    #[validate(max_length(255))]
    subject_en: Option<String>,
    #[validate(max_length(255))]
    preheader_es: Option<String>,
    #[validate(max_length(255))]
    preheader_en: Option<String>,
    #[validate(max_length(100_000))]
    body_es: Option<String>,
    #[validate(max_length(100_000))]
    body_en: Option<String>,
    #[validate(required)]
    sender: Option<String>,
}

impl ValidatesRequest for PreviewNewsletter {
    async fn authorize(_request: &Request) -> laravel::Result<bool> {
        Ok(true)
    }

    async fn rules(&self, _request: &Request, rules: Rules) -> laravel::Result<Rules> {
        Ok(with_known_sender(rules))
    }
}

/// `SendNewsletterRequest`'s rules; [`send`] runs its `after` hook.
// @parity form-request:App\Http\Requests\SendNewsletterRequest
#[laravel::input]
#[validate(anyone)]
pub struct SendNewsletter {
    #[validate(required, one_of(["now", "later"]))]
    when: String,
    #[validate(
        required_if(when, "later"),
        date_format("%Y-%m-%dT%H:%M").message("The scheduled at field must match the format Y-m-d\\TH:i.")
    )]
    scheduled_at: Option<String>,
    #[validate(required)]
    confirmation: String,
}

/// Both language versions of the unsaved draft, as the editor has it now.
// @parity route:POST /admin/newsletters/preview
pub async fn preview(Valid(form): Valid<PreviewNewsletter>) -> laravel::Result<Json<Map<String, Value>>> {
    // `new Newsletter($request->validated())`: every text the form left out reads as empty.
    let draft = Newsletter::unsaved(NewsletterTexts {
        subject_es: form.subject_es.unwrap_or_default(),
        subject_en: form.subject_en.unwrap_or_default(),
        preheader_es: form.preheader_es,
        preheader_en: form.preheader_en,
        body_es: form.body_es.unwrap_or_default(),
        body_en: form.body_en.unwrap_or_default(),
        sender: form.sender.unwrap_or_default(),
    });

    Ok(Json(previews(&draft)?))
}

/// The saved version, both languages, to the admin's own inbox. The mailer is called in the
/// request: a refusal from it is a message for the admin, not a 500 page.
// @parity route:POST /admin/newsletters/{newsletter}/test
pub async fn test(
    Authenticated(user): Authenticated<User>,
    newsletter: Newsletter,
    request: Request,
) -> laravel::Result<Redirect> {
    let email = user.email.clone();
    if let Err(error) = newsletters::send_test(&newsletter, TestRecipient::User(Box::new(user))).await {
        let message = translate("Could not send the test: :reason").replace(":reason", &error.to_string());
        laravel::report(error);
        return Ok(back(&request).with("error", message));
    }

    Ok(back(&request).with(
        "success",
        translate("Test sent to :email (Spanish and English).").replace(":email", &email),
    ))
}

// @parity route:POST /admin/newsletters/{newsletter}/send
pub async fn send(newsletter: Newsletter, request: Request) -> laravel::Result<Redirect> {
    let form = request.validate::<SendNewsletter>().await?;
    let scheduled_at = confirmed(&form)?;
    let sent = match scheduled_at {
        None => newsletters::send_now(&newsletter).await,
        Some(at) => newsletters::schedule(&newsletter, at).await,
    };

    if let Err(error) = sent {
        return Ok(back(&request).with("error", refused(error)?));
    }

    let message = if scheduled_at.is_none() {
        "Sending started."
    } else {
        "Newsletter scheduled."
    };

    Ok(to_show(newsletter.id).with("success", translate(message)))
}

/// What to tell the admin about a refused send: a message, or a field error for a time that has
/// passed.
fn refused(error: laravel::Error) -> laravel::Result<String> {
    match error.downcast_ref::<Refusal>() {
        // Validated as future a moment ago, but the minute may have turned.
        Some(Refusal::PastTime) => invalid!(scheduled_at => translate("Pick a time in the future.")),
        Some(Refusal::WrongStatus { .. }) => Ok(translate("Only a draft can be sent or scheduled.")),
        None => Err(error),
    }
}

// @parity route:POST /admin/newsletters/{newsletter}/unschedule
pub async fn unschedule(newsletter: Newsletter, request: Request) -> laravel::Result<Redirect> {
    if let Err(error) = newsletters::unschedule(&newsletter).await {
        if !matches!(error.downcast_ref::<Refusal>(), Some(Refusal::WrongStatus { .. })) {
            return Err(error);
        }
        return Ok(back(&request).with(
            "error",
            translate("It is no longer scheduled: it may already be going out."),
        ));
    }

    Ok(back(&request).with("success", translate("Back to draft.")))
}

/// `SendNewsletterRequest::after()`: the confirmation word, and a send time that exists in
/// Madrid and is still ahead. The time to schedule for, or `None` to send now.
fn confirmed(form: &SendNewsletter) -> laravel::Result<Option<Timestamp>> {
    let mut errors = InvalidInput::new();
    let word = confirmation_word();
    if php_str::trim(&form.confirmation).to_uppercase() != word {
        errors.add(
            "confirmation",
            translate("Type :word to confirm.").replace(":word", &word),
        );
    }

    let mut scheduled_at = None;
    if form.when != "now" {
        match madrid_time(form.scheduled_at.as_deref().unwrap_or_default()) {
            Some(at) if at > laravel::now().timestamp() => scheduled_at = Some(at),
            Some(_) => {
                errors.add("scheduled_at", translate("Pick a time in the future."));
            }
            None => {
                errors.add(
                    "scheduled_at",
                    translate("That time does not exist in :zone: the clocks go forward then.")
                        .replace(":zone", TIMEZONE),
                );
            }
        }
    }

    if errors.is_empty() {
        Ok(scheduled_at)
    } else {
        Err(errors.into())
    }
}

/// The instant a validated `Y-m-d\TH:i` names in Madrid, or `None` for a time the change to
/// summer time skips: PHP shifts that one forward, which the request reads as a time that does
/// not exist. A time the change back repeats is the first of the two, as PHP reads it.
fn madrid_time(input: &str) -> Option<Timestamp> {
    let local = DateTime::strptime(DATETIME_FORMAT, input).ok()?;
    let zone = TimeZone::get(TIMEZONE).ok()?;
    let ambiguous = zone.to_ambiguous_zoned_datetime(local);
    if matches!(ambiguous.offset(), AmbiguousOffset::Gap { .. }) {
        return None;
    }

    ambiguous.compatible().ok().map(|zoned| zoned.timestamp())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[laravel::test(app = crate::testing::create)]
    async fn a_refusal_from_the_service_on_schedule_becomes_a_field_error(_app: Application) -> laravel::Result<()> {
        let newsletter = Newsletter::factory().create().await?;
        let refusal = newsletters::schedule(&newsletter, laravel::now().timestamp())
            .await
            .expect_err("a refusal");

        let error = refused(refusal).expect_err("a field error");

        let invalid = error.downcast_ref::<InvalidInput>().expect("a validation error");
        assert_eq!(
            serde_json::to_value(invalid.errors()).expect("the errors"),
            serde_json::json!({ "scheduled_at": ["Pick a time in the future."] })
        );

        Ok(())
    }

    #[test]
    fn reads_the_time_in_madrid() {
        let at = madrid_time("2026-12-08T09:30").unwrap();
        assert_eq!(at.to_string(), "2026-12-08T08:30:00Z");
    }

    #[test]
    fn refuses_the_hour_summer_time_skips() {
        assert!(madrid_time("2027-03-28T02:30").is_none());
    }

    #[test]
    fn takes_the_first_of_the_hour_winter_time_repeats() {
        let at = madrid_time("2026-10-25T02:30").unwrap();
        assert_eq!(at.to_string(), "2026-10-25T00:30:00Z");
    }
}
