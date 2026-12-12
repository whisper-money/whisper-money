//! `routes/api-v1.php`: the public API, mounted at `/api/v1` under the stateless `api-v1` group.

use laravel::http::{Method, MiddlewareGroup};
use laravel::prelude::*;

use crate::http::handlers::api_v1::spaces;
use crate::http::middleware::{
    authenticate_api_request, ensure_api_access, handle_idempotency_key, record_api_request,
    throttle_api_requests_by_ip, throttle_api_v1,
};

/// The route names PHP gives the endpoints, which the usage metric records: `(method, uri, name)`.
const ENDPOINTS: &[(&str, &str, &str)] = &[
    ("GET", "/api/v1/spaces", "api.v1.spaces.index"),
    #[cfg(feature = "test-hooks")]
    ("POST", "/api/v1/_test/echo", "api.v1._test.echo"),
    #[cfg(feature = "test-hooks")]
    ("GET", "/api/v1/_test/space", "api.v1._test.space"),
    #[cfg(feature = "test-hooks")]
    ("GET", "/api/v1/_test/boom", "api.v1._test.boom"),
];

/// The `api-v1` middleware group, in PHP's order.
// @parity middleware:group:api-v1 partial
// Partial: OAuth bearer tokens (D8).
pub fn group() -> MiddlewareGroup {
    MiddlewareGroup::new()
        .with(throttle_api_requests_by_ip)
        .with(authenticate_api_request)
        .with(record_api_request)
        .with(throttle_api_v1)
        .with(ensure_api_access)
        .with(handle_idempotency_key)
}

/// The routes under `/api/v1`, relative to the `api` group's `/api` prefix.
pub fn routes(route: &mut Router) {
    route.prefix("/v1").middleware(group()).group(|route| {
        route.get("/spaces", spaces::index);

        #[cfg(feature = "test-hooks")]
        {
            use crate::http::handlers::api_v1::test_routes;

            route.post("/_test/echo", test_routes::echo);
            route.get("/_test/space", test_routes::space);
            route.get("/_test/boom", test_routes::boom);
        }
    });
}

/// The name PHP gives the route, or its URI as PHP falls back to it. A `HEAD` is the `GET` route's.
#[must_use]
pub fn endpoint(method: &Method, uri: &str) -> String {
    let method = if *method == Method::HEAD { &Method::GET } else { method };

    ENDPOINTS
        .iter()
        .find(|(candidate, path, _)| *candidate == method.as_str() && *path == uri)
        .map_or_else(
            || uri.trim_start_matches('/').to_owned(),
            |(_, _, name)| (*name).to_owned(),
        )
}
