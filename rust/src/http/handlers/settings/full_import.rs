//! `App\Http\Controllers\Settings\FullImportController`: the import page in Settings, with the
//! history of past imports and their undo, and the wizard's page.

use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::validation::InvalidInput;
use serde_json::json;

use crate::config::accounts::Accounts;
use crate::enums::ImportStatus;
use crate::http::handlers::translate;
use crate::jobs::UndoImportJob;
use crate::models::{Import, ImportPolicy, User, php_date};
use crate::services::imports::presenter;

/// Where both pages send the user back to.
const INDEX: &str = "/settings/import";

// @parity route:GET /settings/import
// @parity inertia:settings/full-import
pub async fn index(Authenticated(user): Authenticated<User>) -> laravel::Result<Page> {
    let accounts = Accounts::current().await?;
    if !user.can_see_full_import_settings(&accounts).await? {
        return Err(laravel::abort(404));
    }

    Ok(inertia::render(
        "settings/full-import",
        props! {
            "canStart" => user.can_use_full_import(&accounts).await?,
            "windowEndsAt" => user.full_import_window_ends_at().await?.map(php_date::iso8601),
            "imports" => presenter::history(&user).await?,
        },
    ))
}

// @parity route:GET /settings/import/new
// @parity inertia:settings/full-import-wizard
pub async fn create(Authenticated(user): Authenticated<User>) -> laravel::Result<Response> {
    if !user.can_use_full_import(&Accounts::current().await?).await? {
        return Ok(Redirect::to(laravel::url::to(INDEX)).into_response());
    }

    Ok(inertia::render("settings/full-import-wizard", props! {}).into_response())
}

/// Claims the import for its undo, so a second click or tab can't queue another, and queues it.
// @parity route:DELETE /settings/import/{import}
pub async fn destroy(Authenticated(user): Authenticated<User>, mut import: Import) -> laravel::Result<Redirect> {
    user.authorize(ImportPolicy::delete, &import).await?;

    let previous_status = import.status;
    let claimed = import.is_undoable()
        && Import::query()
            .filter(Import::id.eq(import.id) & Import::undone_at.is_null() & Import::status.eq(previous_status))
            .update()
            .status(ImportStatus::Undoing)
            .await?
            == 1;
    if !claimed {
        return Ok(back_with_error("This import cannot be undone."));
    }
    import.status = ImportStatus::Undoing;

    import
        .record_stats(json!({ "undo": {
            "previous_status": previous_status,
            "requested_at": php_date::iso8601(laravel::now().timestamp()),
            "failed": false,
        }}))
        .await?;

    if let Err(error) = (UndoImportJob { import: import.clone() }).dispatch().await {
        // Claimed but never queued, the import would stay "undoing" for good: it goes back to how
        // it was, and the user can try again.
        tracing::error!(import_id = %import.id, %error, "The full import undo could not be queued");
        Import::query()
            .filter(Import::id.eq(import.id) & Import::status.eq(ImportStatus::Undoing))
            .update()
            .status(previous_status)
            .await?;

        return Ok(back_with_error("The undo could not be started. Try again."));
    }

    tracing::info!(
        import_id = %import.id,
        user_id = %import.user_id,
        previous_status = ?previous_status,
        "Full import undo requested"
    );

    Ok(Redirect::to(laravel::url::to(INDEX)).with("success", translate("The import is being undone.")))
}

fn back_with_error(message: &str) -> Redirect {
    Redirect::to(laravel::url::to(INDEX)).with_errors(InvalidInput::new().with("import", translate(message)))
}
