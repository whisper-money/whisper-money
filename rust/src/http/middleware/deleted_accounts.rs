use laravel::http::{Next, middleware};
use laravel::prelude::*;

use crate::models::Account;
use crate::models::concerns::SoftDeletes;

/// A deleted account named by the route is a `404` before anything validates the request, as
/// PHP's route model binding leaves soft-deleted rows out. The framework's binding finds them.
#[middleware]
pub async fn hide_deleted_accounts(request: Request, next: Next) -> laravel::Result<Response> {
    let account: Account = request.model("account").await?;
    if account.is_deleted() {
        laravel::abort!(404);
    }

    Ok(next.run(request).await)
}
