//! `App\Http\Controllers\MonthlySummaryController`: the monthly summaries a reader can look back
//! at. The public link and the dashboard notice are sub-resources (`share`, `dismissal`).
//!
//! Left for the next part of C5: `card`, the PNG cards the report's thumbnails point at, and the
//! public page at `/s/{token}` that `shareUrl` links to.

pub mod dismissal;
pub mod share;

use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use serde_json::{Value, json};

use crate::enums::MonthlySummaryCard;
use crate::http::middleware::current_language;
use crate::models::{MonthlySummary, User, php_date, php_json};
use crate::services::monthly_summary::report::Report;
use crate::services::monthly_summary::{achievements, analysis_eligible, card_picker};
use crate::services::notification_feed;

/// The months that have been sent, newest first.
// @parity route:GET /summaries
// @parity inertia:monthly-summaries/index
pub async fn index(Authenticated(user): Authenticated<User>) -> laravel::Result<Page> {
    let summaries = MonthlySummary::sent_to(&user).get().await?;

    Ok(inertia::render(
        "monthly-summaries/index",
        props! {
            summaries => summaries.iter().map(list_row).collect::<Vec<_>>(),
        },
    ))
}

/// One month back as the sentences it was sent with, the medals around it and the cards it can
/// produce. Reading it reads its row in the bell.
// @parity route:GET /summaries/{summary}
// @parity inertia:monthly-summaries/show
pub async fn show(Authenticated(user): Authenticated<User>, monthly_summary: MonthlySummary) -> laravel::Result<Page> {
    owned_by(&monthly_summary, &user)?;
    notification_feed::mark_read_for_summary(&monthly_summary).await?;

    let language = current_language();
    let money_locale = user.formatting_locale();
    let pro = analysis_eligible(&user).await?;
    let report = Report::new(&monthly_summary, &language, &money_locale).present(pro);
    let achievements = achievements::for_summary(&user, &monthly_summary, &language).await?;

    Ok(inertia::render(
        "monthly-summaries/show",
        props! {
            summary => list_row(&monthly_summary),
            report => report,
            analysis => monthly_summary.ai_analysis.clone(),
            achievements => achievements,
            cards => card_options(&monthly_summary),
            shareUrl => monthly_summary
                .share_token
                .as_ref()
                .map(|token| laravel::url::to(&format!("/s/{token}"))),
        },
    ))
}

fn owned_by(summary: &MonthlySummary, user: &User) -> laravel::Result<()> {
    if summary.user_id != user.id {
        laravel::abort!(404);
    }

    Ok(())
}

/// A summary as the history and the report list it (`listRow`).
fn list_row(summary: &MonthlySummary) -> Value {
    json!({
        "id": summary.id,
        "period": summary.period,
        "card": summary.card,
        "complete": summary.complete,
        "sent_at": summary.sent_at.map(php_date::iso8601),
        "shared": summary.share_token.is_some(),
        "payload": php_json::as_php_array(&summary.payload),
    })
}

/// The chosen card first, then the alternatives, each with the thumbnail the grid paints: the
/// default shape and skin (`cardOptions`).
fn card_options(summary: &MonthlySummary) -> Vec<Value> {
    std::iter::once(summary.card)
        .chain(card_picker::alternatives(&summary.payload, Some(summary.card)))
        .map(|card: MonthlySummaryCard| {
            let name = card.as_str();
            json!({
                "card": name,
                "chosen": card == summary.card,
                "preview": laravel::url::to(&format!("/summaries/{}/card/{name}/feed/light?preview=1", summary.id)),
            })
        })
        .collect()
}
