use laravel::http::middleware::PreventRequestForgery;
use laravel::prelude::*;

use crate::http::handlers::test_hooks;
use crate::http::middleware::track_last_active_at;

/// The routes are in the `web` group, so `login-as` starts the same session as a real login. The
/// parity driver isn't a browser and has no CSRF token, so they skip the CSRF check. Nor are they
/// a visit: the driver calls them with the test's session before it stops the clock, which would
/// count a visit on the real day.
pub fn routes(route: &mut Router) {
    route
        .prefix("/_test")
        .without_middleware::<PreventRequestForgery>()
        .without_middleware::<track_last_active_at>()
        .group(|route| {
            route.get("/health", test_hooks::health);
            route.post("/login-as", test_hooks::login_as);
            route.post("/clock", test_hooks::clock);
            route.post("/reset", test_hooks::reset);
            route.post("/config", test_hooks::config);
            route.post("/fake", test_hooks::fake);
            route.get("/captured/{kind}", test_hooks::captured);
            route.post("/http-stubs", test_hooks::http_stubs);
            route.get("/http-requests", test_hooks::http_requests);
            route.post("/probe", test_hooks::probe);
        });
}
