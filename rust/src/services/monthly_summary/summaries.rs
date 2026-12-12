//! `App\Services\MonthlySummary\Summaries`: creating and freezing the summary of one user and month.
//!
//! A summary is written once. The send window spans eight days and a pass can be retried inside it,
//! so freezing is idempotent: the figures are frozen on the first pass, and later passes reuse them
//! rather than quietly reporting a different month than the one the reader was told about. The one
//! exception is a summary frozen while the month was still incomplete and revisited before it was
//! sent: the missing bank has reported since, so it is frozen again.

use laravel::model::{create, update};
use laravel::time::civil::Date;

use super::{builder, card, card_picker};
use crate::models::{MonthlySummary, User};
use crate::support::dates::year_month;

/// The user's summary of the month holding `month`, whichever space it was frozen in (`find`).
///
/// # Errors
///
/// Fails when the summaries can't be read.
pub async fn find(user: &User, month: Date) -> laravel::Result<Option<MonthlySummary>> {
    MonthlySummary::query()
        .filter(MonthlySummary::user_id.eq(user.id) & MonthlySummary::period.eq(year_month(month)))
        .first()
        .await
}

/// The frozen summary of the month, built if there isn't one yet; `None` when the month has
/// nothing worth reporting (`freeze`).
///
/// # Errors
///
/// Fails when the month can't be read, the summary can't be saved or an outdated card can't be
/// thrown away.
pub async fn freeze(user: &mut User, month: Date, complete: bool) -> laravel::Result<Option<MonthlySummary>> {
    let existing = find(user, month).await?;
    if let Some(existing) = existing.as_ref().filter(|summary| !worth_refreezing(summary, complete)) {
        return Ok(Some(existing.clone()));
    }

    let payload = builder::build(user, month, complete).await?;
    let goal_name = payload["goal"]["name"].as_str().map(str::to_owned);
    let previous_goal_percent = builder::previous_goal_percent(user, month, goal_name.as_deref()).await?;
    let Some(card) = card_picker::pick(&payload, previous_goal_percent) else {
        return Ok(None);
    };
    let space_id = user.active_space().await?.id;

    let id = match existing {
        Some(existing) => {
            update!(MonthlySummary::query().filter(MonthlySummary::id.eq(existing.id)) {
                space_id: space_id,
                payload: payload,
                card: card,
                complete: complete,
            })
            .await?;
            // The figures changed, so yesterday's picture is a lie.
            card::forget(&existing).await?;
            existing.id
        }
        None => {
            create!(MonthlySummary {
                user_id: user.id,
                space_id,
                period: year_month(month),
                payload,
                card,
                complete,
            })
            .await?
            .id
        }
    };

    MonthlySummary::find(id).await
}

/// A summary frozen mid-month and never sent is frozen again once the month completes. One that has
/// gone out never moves: the reader has the old figures in their inbox.
fn worth_refreezing(summary: &MonthlySummary, complete: bool) -> bool {
    summary.sent_at.is_none() && !summary.complete && complete
}
