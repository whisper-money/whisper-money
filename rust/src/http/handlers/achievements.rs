//! `App\Http\Controllers\AchievementController`: the progress screen, every medal a reader has
//! earned and every one still to come, and each earned medal as a picture to share.

use laravel::http::header::{self, HeaderValue};
use laravel::inertia::{self, Page};
use laravel::prelude::*;
use laravel::storage;

use crate::enums::{CardFormat, CardTheme};
use crate::http::middleware::current_language;
use crate::models::{Achievement, User};
use crate::rules::php_boolean;
use crate::services::achievements::card::{self, Card};
use crate::services::achievements::catalog;
use crate::services::achievements::progress;

// @parity route:GET /progress
// @parity inertia:achievements/index
pub async fn index(Authenticated(user): Authenticated<User>) -> laravel::Result<Page> {
    Ok(inertia::render("achievements/index", progress::for_user(&user).await?))
}

#[laravel::query]
pub struct CardQuery {
    /// `?amount=0` leaves a money medal's figure off; on unless it says otherwise.
    amount: Option<String>,
    /// `?preview=1` paints the picture instead of saving it.
    preview: Option<String>,
}

/// One earned medal as a PNG, drawn on the first request and kept on the private disk. Only a
/// medal this reader has earned: a locked one has no name on the screen for a reason.
// @parity route:GET /progress/medal/{medal}/{format}/{theme}
pub async fn card(
    Authenticated(user): Authenticated<User>,
    Params((medal, format, theme)): Params<(String, String, String)>,
    query: Query<CardQuery>,
) -> laravel::Result<Response> {
    let Query(CardQuery { amount, preview }) = query;
    let definition = catalog::find(&medal).ok_or_else(|| laravel::abort(404))?;
    let theme = parse::<CardTheme>(&theme)?;
    let format = parse::<CardFormat>(&format)?;
    if !format.is_shareable() {
        return Err(laravel::abort(404));
    }
    let achievement = Achievement::query()
        .filter(Achievement::user_id.eq(user.id) & Achievement::key.eq(medal.as_str()))
        .first()
        .await?
        .ok_or_else(|| laravel::abort(404))?;

    let card = Card {
        user_id: user.id,
        achieved_on: achievement.achieved_on,
        definition,
        currency: catalog::currency_for(&user.currency_code),
        language: &current_language(),
        format_locale: &user.formatting_locale(),
        format,
        theme,
        amount: amount.as_deref().is_none_or(php_boolean),
        pro: user.has_pro_plan().await?,
    };
    let path = match card.path().await {
        Ok(path) => path,
        Err(error) => {
            tracing::error!(error = %error, medal = %medal, "medal card render failed");

            return Err(laravel::abort(503));
        }
    };

    let mut response = storage::disk(card::DISK)?.get(&path).await?.into_response();
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("image/png"));
    if preview.as_deref().is_some_and(php_boolean) {
        // Written as Symfony normalises it. Minutes, not days: long enough that changing your mind redraws nothing, short enough
        // that the browser doesn't hold a picture of somebody's money all day.
        let name = path.rsplit('/').next().unwrap_or(&path);
        headers.insert(
            header::CONTENT_DISPOSITION,
            HeaderValue::try_from(format!("inline; filename={name}"))?,
        );
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("max-age=300, private"));
    } else {
        let name = card.filename();
        headers.insert(
            header::CONTENT_DISPOSITION,
            HeaderValue::try_from(format!("attachment; filename={name}"))?,
        );
        // Symfony's default for a response that sets no cache headers of its own.
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache, private"));
    }

    Ok(response)
}

/// A path segment as one of an enum's values, or a 404 (`tryFrom()` then `abort_if`).
fn parse<T: serde::de::DeserializeOwned>(value: &str) -> laravel::Result<T> {
    serde_json::from_value(serde_json::Value::from(value)).map_err(|_| laravel::abort(404))
}
