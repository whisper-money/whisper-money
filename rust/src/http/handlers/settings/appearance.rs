//! The appearance page, where the settings open.

use laravel::inertia::{self, Page, props};
use laravel::prelude::*;

pub async fn edit() -> Page {
    inertia::render("settings/appearance", props! {})
}

/// `/settings` opens the appearance page: a `302` for every method the router takes (not `QUERY`).
pub async fn index() -> Redirect {
    Redirect::to(laravel::url::to("/settings/appearance"))
}
