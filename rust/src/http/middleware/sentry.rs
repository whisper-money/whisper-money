use laravel::http::{Next, middleware};
use laravel::prelude::*;

use crate::http::current_user;
use crate::services::error_tracking;

/// Lets Sentry know the request an error happened in. Global, so it also covers what fails before
/// the request reaches a route.
#[middleware]
pub async fn set_sentry_request(request: Request, next: Next) -> Response {
    error_tracking::set_request(&request);

    next.run(request).await
}

/// Lets Sentry know the route the request matched.
#[middleware]
pub async fn set_sentry_route(request: Request, next: Next) -> Response {
    if let Some(route) = request.current_route() {
        error_tracking::set_route(route.uri());
    }

    next.run(request).await
}

/// Lets Sentry know who the request is from: `App\Http\Middleware\SetSentryUser`.
#[middleware]
pub async fn set_sentry_user(request: Request, next: Next) -> laravel::Result<Response> {
    if let Some(user) = current_user(&request).await? {
        error_tracking::set_user(&user);
    }

    Ok(next.run(request).await)
}
