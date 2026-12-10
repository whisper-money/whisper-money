use laravel::http::{Next, middleware};
use laravel::prelude::*;

use crate::models::concerns::SoftDeletes;
use crate::models::{Account, Category, Label};

/// A deleted account named by the route is a `404` before anything validates the request, as
/// PHP's route model binding leaves soft-deleted rows out. The framework's binding finds them.
#[middleware]
pub async fn hide_deleted_accounts(request: Request, next: Next) -> laravel::Result<Response> {
    abort_if_deleted::<Account>(&request, "account").await?;

    Ok(next.run(request).await)
}

/// As [`hide_deleted_accounts`], for a category.
#[middleware]
pub async fn hide_deleted_categories(request: Request, next: Next) -> laravel::Result<Response> {
    let category: Category = request.model("category").await?;
    if category.is_deleted() {
        laravel::abort!(404);
    }

    Ok(next.run(request).await)
}

/// As [`hide_deleted_accounts`], for a label.
#[middleware]
pub async fn hide_deleted_labels(request: Request, next: Next) -> laravel::Result<Response> {
    let label: Label = request.model("label").await?;
    if label.is_deleted() {
        laravel::abort!(404);
    }

    Ok(next.run(request).await)
}
