//! `App\Http\Controllers\EmailUnsubscribeController`: one-click unsubscribe from a recurring email.
//!
//! Reached from a signed link in a mail's footer and from its `List-Unsubscribe` header, so it
//! answers POST as well as GET: RFC 8058 clients (Gmail, Apple Mail) post to it without a browser.
//! No login: the signature is the authorisation, and the only thing a link can do is switch off the
//! one preference its route names.

use std::collections::BTreeMap;

use laravel::http::Method;
use laravel::prelude::*;
use laravel::view::{data, view};

use crate::http::handlers::settings;
use crate::http::handlers::settings::notifications::NotificationColumns;
use crate::http::middleware::current_language;
use crate::locale::Translations;
use crate::models::newsletter_recipient;
use crate::models::{User, UserSetting};

/// A preference a link may switch off: its key in [`NotificationColumns`] and what to say once it
/// is off.
struct Preference {
    key: &'static str,
    title: &'static str,
    body: &'static str,
}

const MONTHLY_SUMMARY: Preference = Preference {
    key: "monthly_summary",
    title: "Monthly summary turned off",
    body: "You will not get the monthly report or its reminder again. Everything else stays as it was.",
};

const ACHIEVEMENTS: Preference = Preference {
    key: "achievements",
    title: "Achievement emails turned off",
    body: "You will not get an email when you unlock an achievement again. They still show up in the app. Everything else stays as it was.",
};

const MARKETING: Preference = Preference {
    key: "marketing",
    title: "Product news and offers turned off",
    body: "You will not get emails about what is new, tips or offers again. Anything about your account, your banks or your billing still reaches you, and so does everything else you have switched on.",
};

/// The query parameter a newsletter's link names its copy by, covered by the signature.
#[laravel::query]
pub struct NewsletterCopy {
    recipient: Option<String>,
}

// @parity route:GET|POST /unsubscribe/monthly-summary/{user}
pub async fn monthly_summary(user: User, request: Request) -> laravel::Result<Response> {
    switch_off(&user, &MONTHLY_SUMMARY).await?;

    answer(&request, &MONTHLY_SUMMARY)
}

// @parity route:GET|POST /unsubscribe/achievements/{user}
pub async fn achievements(user: User, request: Request) -> laravel::Result<Response> {
    switch_off(&user, &ACHIEVEMENTS).await?;

    answer(&request, &ACHIEVEMENTS)
}

/// A newsletter's link also names the copy it came in, so the unsubscribe is put down to that
/// newsletter. Any other marketing link records nothing more.
// @parity route:GET|POST /unsubscribe/marketing/{user}
pub async fn marketing(user: User, Query(copy): Query<NewsletterCopy>, request: Request) -> laravel::Result<Response> {
    switch_off(&user, &MARKETING).await?;
    if let Some(recipient) = copy.recipient.filter(|recipient| !recipient.is_empty()) {
        newsletter_recipient::record_unsubscribe(&recipient, user.id).await?;
    }

    answer(&request, &MARKETING)
}

async fn switch_off(user: &User, preference: &Preference) -> laravel::Result<()> {
    UserSetting::update_or_create(
        UserSetting::user_id.eq(user.id),
        NotificationColumns::from_preferences(&BTreeMap::from([(preference.key.to_owned(), false)])),
    )
    .await?;

    Ok(())
}

/// The page that says what was switched off, or, to a one-click client, an empty 200.
fn answer(request: &Request, preference: &Preference) -> laravel::Result<Response> {
    if request.method() == Method::POST {
        return Ok(String::new().into_response());
    }

    let language = current_language();
    let lines = Translations::of(&language);

    Ok(view(
        "rust::emails.unsubscribed",
        data! {
            lang => language,
            title => lines.get(preference.title),
            body => lines.get(preference.body),
            preferences_url => route!(settings::notifications::index)?,
            preferences_label => lines.get("Change your email preferences"),
        },
    )
    .into_response())
}
