//! The appearance page, where the settings open: closures of `routes/settings.php`.

use laravel::inertia::{self, Page, props};
use laravel::prelude::*;

// @parity route:GET /settings/appearance
// @parity inertia:settings/appearance
pub async fn edit() -> Page {
    inertia::render("settings/appearance", props! {})
}

/// `Route::redirect('settings', '/settings/appearance')`: a `302` for every method the
/// router takes (not `QUERY`).
// @parity route:GET|POST|PUT|PATCH|DELETE|OPTIONS|QUERY /settings
pub async fn index() -> Redirect {
    Redirect::to(laravel::url::to("/settings/appearance"))
}
