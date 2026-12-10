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
    if is_write(&request) && HIJACK_ROUTES.contains(&request.path()) && is_shared_account(&request).await? {
        return Ok(refuse(&request));
    }

    Ok(next.run(request).await)
}

/// Keeps the accounts whose credentials are public away from a route's writes: the
/// `block-shared` alias of `BlockSharedAccountActions`.
// @parity middleware:alias:block-shared
#[middleware]
pub async fn block_shared(request: Request, next: Next) -> laravel::Result<Response> {
    if is_write(&request) && is_shared_account(&request).await? {
        return Ok(refuse(&request));
    }

    Ok(next.run(request).await)
}

/// Keeps the demo account alone away from a route's writes: the `block-demo` alias of
/// `BlockSharedAccountActions`. The press account keeps what it needs, such as creating MCP tokens.
// @parity middleware:alias:block-demo
#[middleware]
pub async fn block_demo(request: Request, next: Next) -> laravel::Result<Response> {
    if is_write(&request)
        && let Some(user) = current_user(&request).await?
        && user.is_restricted_demo_account(&Accounts::current().await?)
    {
        return Ok(refuse(&request));
    }

    Ok(next.run(request).await)
}

fn is_write(request: &Request) -> bool {
    matches!(
        *request.method(),
        Method::POST | Method::PUT | Method::PATCH | Method::DELETE
    )
}

async fn is_shared_account(request: &Request) -> laravel::Result<bool> {
    Ok(match current_user(request).await? {
        Some(user) => user.is_restricted_shared_account(&Accounts::current().await?),
        None => false,
    })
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
