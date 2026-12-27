//! Marks the responses of the application's own routes, so the parity driver can tell a test that
//! reached Rust's code from one that only met the fallback's `404` or the `/_test/*` hooks.

use laravel::http::{Next, Request, Response, middleware};

/// The response header naming the route that answered, as `GET /privacy`.
pub const HEADER: &str = "x-parity-route";

#[middleware]
pub async fn mark_app_route(request: Request, next: Next) -> Response {
    let route = request
        .current_route()
        .filter(|route| is_app_route(route.uri()))
        .map(|route| format!("{} {}", request.method(), route.uri()));

    let response = next.run(request).await;

    match route {
        Some(route) => response.with_header(HEADER, route),
        None => response,
    }
}

/// Neither a fallback (its URI ends with the catch-all `{fallback}` parameter) nor a test hook, nor a
/// page a test mounted (`/testing/{name}`).
fn is_app_route(uri: &str) -> bool {
    !uri.ends_with("{fallback}") && uri != "/_test" && !uri.starts_with("/_test/") && !uri.starts_with("/testing/")
}
