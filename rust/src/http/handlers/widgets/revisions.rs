//! `WidgetRevisionController`: goes back to an earlier revision of a user widget, from its menu on
//! the dashboard.

use laravel::prelude::*;

use crate::enums::WidgetOrigin;
use crate::http::redirects::back;
use crate::models::{User, WidgetDefinition, WidgetDefinitionPolicy};
use crate::rules::{RawInput, trimmed_input};
use crate::services::widgets::definitions;

/// Saves the revision asked for as the widget's newest. A revision the widget no longer keeps, or
/// one that no longer passes, comes back as a form error on `revision`.
// @parity form-request:App\Http\Requests\Widgets\RevertWidgetRequest
// @parity route:POST /widgets/{widget}/revert
pub async fn revert(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Redirect> {
    let widget: WidgetDefinition = request.model("widget").await?;
    let body = trimmed_input(request.parse()?);
    let mut input = RawInput::default();
    let revision = super::revision(&mut input, &body);
    let revision = input.validated(revision)?;
    user.authorize(WidgetDefinitionPolicy::update, &widget).await?;

    if let Err(invalid) = definitions::revert(&widget, revision, WidgetOrigin::Web).await? {
        return Err(invalid.into_validation("revision").into());
    }

    Ok(back(&request))
}
