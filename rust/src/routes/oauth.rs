//! The OAuth server's stateless routes and the MCP endpoints (`routes/ai.php`,
//! `Mcp::oauthRoutes()`): no session, no CSRF token and no middleware group.

use laravel::prelude::*;

use crate::http::handlers::mcp;
use crate::http::handlers::oauth::{client, discovery, token};
use crate::http::middleware::{
    authenticate_mcp_oauth, authenticate_mcp_token, deny_framing, read_json_bodies_as_fields, set_sentry_route,
    throttle_by_ip, throttle_mcp, validate_mcp_headers, validate_mcp_origin,
};

pub fn routes(route: &mut Router) {
    #[cfg(feature = "test-hooks")]
    route
        .middleware(crate::test_hooks::exercised::mark_app_route)
        .middleware(set_sentry_route)
        .group(endpoints);
    #[cfg(not(feature = "test-hooks"))]
    route.middleware(set_sentry_route).group(endpoints);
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
        .post("/oauth/register", client::store)
        .middleware(read_json_bodies_as_fields);

    route
        .post("/oauth/token", token::store)
        .middleware(deny_framing)
        .middleware(throttle_by_ip);

    for uri in ["/mcp", "/mcp/oauth"] {
        route.get(uri, mcp::no_stream).middleware(validate_mcp_origin);
        route.delete(uri, mcp::no_stream).middleware(validate_mcp_origin);
    }
    route
        .post("/mcp", mcp::store)
        .middleware(validate_mcp_origin)
        .middleware(validate_mcp_headers)
        .middleware(authenticate_mcp_token)
        .middleware(throttle_mcp);
    route
        .post("/mcp/oauth", mcp::store)
        .middleware(validate_mcp_origin)
        .middleware(validate_mcp_headers)
        .middleware(authenticate_mcp_oauth)
        .middleware(throttle_mcp);
}
