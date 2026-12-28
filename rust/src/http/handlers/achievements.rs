//! `App\Http\Controllers\AchievementController`: the progress screen, every medal a reader has
//! earned and every one still to come, and each earned medal as a picture to share.

use laravel::inertia::{self, Page};
use laravel::prelude::*;

use crate::enums::{CardFormat, CardTheme};
use crate::http::handlers::enum_segment;
use crate::http::middleware::current_language;
use crate::models::{Achievement, User};
use crate::rules::boolean_input;
use crate::services::achievements::card::{self, Card};
use crate::services::achievements::catalog;
use crate::services::achievements::progress;
use crate::services::cards;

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
    let theme = enum_segment::<CardTheme>(&theme)?;
    let format = enum_segment::<CardFormat>(&format)?;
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
        amount: amount.as_deref().is_none_or(boolean_input),
        pro: user.has_pro_plan().await?,
    };
    let path = match card.path().await {
        Ok(path) => path,
        Err(error) => {
            tracing::error!(error = %error, medal = %medal, "medal card render failed");

            return Err(laravel::abort(503));
        }
    };

    cards::png_response(
        card::DISK,
        &path,
        &card.filename(),
        preview.as_deref().is_some_and(boolean_input),
    )
    .await
}
