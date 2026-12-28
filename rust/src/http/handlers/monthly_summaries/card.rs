//! One of a month's cards as a PNG (`MonthlySummaryController::card`): painted inside the report
//! screen as a preview, or saved as a file to post.

use laravel::prelude::*;

use super::owned_by;
use crate::enums::{CardFormat, CardTheme, MonthlySummaryCard};
use crate::http::handlers::enum_segment;
use crate::http::middleware::current_language;
use crate::models::{MonthlySummary, User};
use crate::rules::boolean_input;
use crate::services::cards;
use crate::services::monthly_summary::card::{self, Card};
use crate::services::monthly_summary::{analysis_eligible, card_picker};

#[laravel::query]
pub struct CardQuery {
    /// `?preview=1` paints the picture instead of saving it.
    preview: Option<String>,
}

/// Drawn on the first request when the send didn't draw it already. Only the shapes the screen
/// offers, and only a card the month has figures for: a hand-typed URL would otherwise draw a goal
/// card for a reader with no goals.
// @parity route:GET /summaries/{summary}/card/{card}/{format}/{theme}
pub async fn show(
    Authenticated(user): Authenticated<User>,
    Params((summary, kind, format, theme)): Params<(String, String, String, String)>,
    Query(CardQuery { preview }): Query<CardQuery>,
) -> laravel::Result<Response> {
    let summary = match summary.parse::<laravel::str::Uuid>() {
        Ok(id) => MonthlySummary::find(id).await?,
        Err(_) => None,
    }
    .ok_or_else(|| laravel::abort(404))?;
    owned_by(&summary, &user)?;
    let kind = enum_segment::<MonthlySummaryCard>(&kind)?;
    let theme = enum_segment::<CardTheme>(&theme)?;
    let format = enum_segment::<CardFormat>(&format)?;
    if !format.is_shareable() || !card_picker::can_draw(kind, &summary.payload) {
        return Err(laravel::abort(404));
    }

    let language = current_language();
    let drawn = async {
        let card = Card {
            summary: &summary,
            kind,
            format,
            theme,
            language: &language,
            pro: analysis_eligible(&user).await?,
        };
        let path = card.path().await?;

        Ok::<_, laravel::Error>((path, card.filename()))
    };
    let (path, filename) = match drawn.await {
        Ok(drawn) => drawn,
        Err(error) => {
            tracing::error!(error = %error, summary = %summary.id, "monthly summary card render failed");

            return Err(laravel::abort(503));
        }
    };

    cards::png_response(
        card::DISK,
        &path,
        &filename,
        preview.as_deref().is_some_and(boolean_input),
    )
    .await
}
