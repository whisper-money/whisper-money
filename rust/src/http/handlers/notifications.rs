//! `App\Http\Controllers\NotificationController`: the bell's full page, and what happens when a
//! row is read.
//!
//! Rows are marked read by being opened rather than by being seen: the panel lists them and a
//! click sends the reader through [`show`], which records the read and lands on whatever the row
//! announced.

use laravel::inertia::{self, Page, props};
use laravel::prelude::*;

use crate::models::User;
use crate::services::notification_feed;

// @parity route:GET /notifications
// @parity inertia:notifications/index
pub async fn index(Authenticated(user): Authenticated<User>) -> laravel::Result<Page> {
    Ok(inertia::render(
        "notifications/index",
        props! { notifications => notification_feed::page(&user).await? },
    ))
}

/// A GET, so a row in the panel can be a plain link: it marks the row read and redirects to what
/// the row is about. Looked up among the reader's own rows, so another reader's row is a 404.
// @parity route:GET /notifications/{notification}
pub async fn show(
    Authenticated(user): Authenticated<User>,
    Params(notification): Params<String>,
) -> laravel::Result<Redirect> {
    Ok(Redirect::to(notification_feed::open(&user, &notification).await?))
}

/// No redirect: the panel hides the dots on its own and fires this in the background, because a
/// full visit would reload every deferred prop on the page just to clear a badge.
// @parity route:POST /notifications/read-all
pub async fn read_all(Authenticated(user): Authenticated<User>) -> laravel::Result<StatusCode> {
    notification_feed::mark_all_read(&user).await?;

    Ok(StatusCode::NO_CONTENT)
}
