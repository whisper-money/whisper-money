//! `Admin\UserController`: every user, newest first, a page at a time.

use laravel::inertia::{self, Page, props};

use serde_json::Value;

use super::rows::user_row;
use crate::http::middleware::current_language;
use crate::locale::language_line;
use crate::models::User;
use crate::models::concerns::SoftDeletes;

const PER_PAGE: u64 = 50;

// @parity route:GET /admin/users
// @parity inertia:admin/users
pub async fn index() -> laravel::Result<Page> {
    let users = User::query()
        .filter(User::not_deleted())
        .order_by(User::created_at.desc())
        .paginate(PER_PAGE)
        .await?
        .map(|user| user_row(&user));

    Ok(inertia::render(
        "admin/users",
        props! { users => with_translated_links(serde_json::to_value(users)?) },
    ))
}

/// The page with its previous and next links labelled in the reader's language, as Laravel's
/// paginator labels them with `__('pagination.previous')` and `__('pagination.next')`.
fn with_translated_links(mut page: Value) -> Value {
    let language = current_language();
    if let Some(links) = page.get_mut("links").and_then(Value::as_array_mut) {
        let last = links.len().saturating_sub(1);
        for (index, key) in [(0, "pagination.previous"), (last, "pagination.next")] {
            if let Some(link) = links.get_mut(index) {
                link["label"] = Value::from(language_line(&language, key));
            }
        }
    }

    page
}
