//! `/mcp/oauth`, the MCP endpoint of the clients that sign in (Claude, ChatGPT…).

use laravel::prelude::*;
use serde_json::json;

/// Partial: the MCP server itself is D9: its transport and tools, and what PHP checks before the
/// token (`ValidateOrigin`, `ValidateMcpHeaders`, `ReorderJsonAccept`). A request that got past the
/// token check is told so.
// @parity route:POST /mcp/oauth partial
pub async fn store() -> Response {
    (
        StatusCode::NOT_IMPLEMENTED,
        Json(json!({ "message": "The MCP server is not available on this backend yet." })),
    )
        .into_response()
}
