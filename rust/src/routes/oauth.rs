//! The OAuth server's stateless routes and the MCP endpoint its tokens open (`routes/ai.php`,
//! `Mcp::oauthRoutes()`): no session, no CSRF token and no middleware group.

use laravel::prelude::*;

use crate::http::handlers::mcp;
use crate::http::handlers::oauth::discovery;
use crate::http::middleware::{authenticate_mcp_oauth, throttle_mcp};

pub fn routes(route: &mut Router) {
    #[cfg(feature = "test-hooks")]
    route
        .middleware(crate::test_hooks::exercised::mark_app_route)
        .group(endpoints);
    #[cfg(not(feature = "test-hooks"))]
    endpoints(route);
}

fn endpoints(route: &mut Router) {
    route.get("/.well-known/oauth-protected-resource", discovery::protected_resource);
    route.get(
        "/.well-known/oauth-protected-resource/{*path}",
        discovery::nested_protected_resource,
    );
    route.get(
        "/.well-known/oauth-authorization-server",
        discovery::authorization_server,
    );
    route.get(
        "/.well-known/oauth-authorization-server/{*path}",
        discovery::authorization_server,
    );

    route
        .post("/mcp/oauth", mcp::store)
        .middleware(authenticate_mcp_oauth)
        .middleware(throttle_mcp);
}
