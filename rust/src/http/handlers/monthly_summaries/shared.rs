//! The public page behind a shared card (`MonthlySummaryShareController`).
//!
//! It carries the picture and a link to the product, and nothing else: no name, no amounts, no
//! breakdown. It exists so that pasting the link unfurls the image, so it asks not to be indexed,
//! and the URL only exists once the owner asked for it.

use laravel::http::header::HeaderValue;
use laravel::prelude::*;
use laravel::view::{data, view};

use crate::enums::{CardFormat, CardTheme};
use crate::http::middleware::current_language;
use crate::locale::Translations;
use crate::models::{MonthlySummary, User};
use crate::services::monthly_summary::analysis_eligible;
use crate::services::monthly_summary::card::Card;

// @parity route:GET /s/{token}
pub async fn show(Params(token): Params<String>) -> laravel::Result<Response> {
    // The route's `[A-Za-z0-9]{20,64}`: anything else never reaches a summary.
    let well_formed = (20..=64).contains(&token.len()) && token.bytes().all(|byte| byte.is_ascii_alphanumeric());
    if !well_formed {
        return Err(laravel::abort(404));
    }
    let summary = MonthlySummary::query()
        .filter(MonthlySummary::share_token.eq(token.as_str()))
        .first()
        .await?
        .ok_or_else(|| laravel::abort(404))?;
    let owner = User::find(summary.user_id).await?.ok_or_else(|| laravel::abort(404))?;

    // Nobody is logged in here, so the request's language is the visitor's. The card belongs to its
    // owner and is drawn in theirs, or every language a visitor browses in mints a copy.
    let drawn = async {
        Card {
            summary: &summary,
            kind: summary.card,
            format: CardFormat::Feed,
            theme: CardTheme::Light,
            language: owner.preferred_locale(),
            pro: analysis_eligible(&owner).await?,
        }
        .url()
        .await
    };
    let image_url = match drawn.await {
        Ok(url) => url,
        Err(error) => {
            tracing::error!(error = %error, summary = %summary.id, "shared monthly summary card render failed");

            return Err(laravel::abort(503));
        }
    };

    let language = current_language();
    let lines = Translations::of(&language);
    let mut response = view(
        "rust::monthly-summaries.shared",
        data! {
            lang => language.replace('_', "-"),
            title => lines.get("A month with Whisper Money"),
            description => lines.get("Percentages and streaks. No amounts."),
            image_url => image_url,
            home_url => laravel::url::to("/").trim_end_matches('/').to_owned(),
            call_to_action => lines.get("Track your own money"),
        },
    )
    .into_response();
    response
        .headers_mut()
        .insert("x-robots-tag", HeaderValue::from_static("noindex, nofollow"));

    Ok(response)
}
