use laravel::http::{Method, Next, middleware};
use laravel::prelude::*;
use laravel::validation::InvalidInput;
use serde_json::json;

use crate::config::accounts::Accounts;
use crate::http::current_user;

/// The routes that would hand one visitor control of a login everybody shares.
const HIJACK_ROUTES: &[&str] = &[
    "/user/two-factor-authentication",
    "/user/confirmed-two-factor-authentication",
    "/user/two-factor-recovery-codes",
];

const MESSAGE: &str = "This action is not available on a shared account.";

/// Keeps the accounts whose credentials are public (demo, press) away from the routes that would
/// lock everybody else out of the login, on every web request: the `auto` mode of
/// `App\Http\Middleware\BlockSharedAccountActions`.
#[middleware]
pub async fn block_shared_account_hijacks(request: Request, next: Next) -> laravel::Result<Response> {
    let is_hijack = matches!(
        *request.method(),
        Method::POST | Method::PUT | Method::PATCH | Method::DELETE
    ) && HIJACK_ROUTES.contains(&request.path());

    if is_hijack
        && let Some(user) = current_user(&request).await?
        && user.is_restricted_shared_account(&Accounts::current().await?)
    {
        return Ok(refuse(&request));
    }

    Ok(next.run(request).await)
}

/// The error stays under `demo` for both accounts: it is the key the settings pages read.
fn refuse(request: &Request) -> Response {
    if request.wants_json() {
        return (StatusCode::FORBIDDEN, Json(json!({ "message": MESSAGE }))).into_response();
    }

    Redirect::back()
        .with_errors(InvalidInput::new().with("demo", MESSAGE))
        .into_response()
}
