//! The MCP server's endpoints: `/mcp`, for the assistants given a personal access token (Claude
//! Code), and `/mcp/oauth`, for the ones that sign in (Claude, ChatGPT…). Both are the same server,
//! [`crate::mcp`].

use laravel::axum::body::Bytes;
use laravel::prelude::*;

use crate::http::current_user;
use crate::mcp::{self, Caller, Reply};

/// The body of the request, which `validate_mcp_headers` read.
#[derive(Clone)]
pub struct RawMessage(pub Bytes);

/// Whether the token the caller came with may change anything.
#[derive(Clone, Copy)]
pub struct WriteAccess(pub bool);

/// Partial: only the tools of `mcp::tools::ALL` are ported, and no resource is.
// @parity route:POST /mcp partial
// @parity route:POST /mcp/oauth partial
pub async fn store(request: Request) -> laravel::Result<Response> {
    let user = current_user(&request).await?.or_abort(401)?;
    let RawMessage(raw) = request
        .extension::<RawMessage>()
        .ok_or_else(|| laravel::Error::msg("The route lacks `validate_mcp_headers`."))?;

    let caller = Caller {
        user,
        can_write: request.extension::<WriteAccess>().is_some_and(|access| access.0),
    };

    Ok(match mcp::answer(raw, &caller).await {
        Reply::Accepted => StatusCode::ACCEPTED
            .into_response()
            .with_header("content-type", "application/json"),
        Reply::Json(status, body) => (status, body)
            .into_response()
            .with_header("content-type", "application/json"),
        Reply::Stream(body) => body
            .into_response()
            .with_header("content-type", "text/event-stream; charset=utf-8")
            .with_header("x-accel-buffering", "no"),
    })
}

/// The server never sends a message of its own and keeps no session, so there is no stream to open
/// and no session to end.
// @parity route:GET /mcp
// @parity route:DELETE /mcp
// @parity route:GET /mcp/oauth
// @parity route:DELETE /mcp/oauth
pub async fn no_stream() -> Response {
    (StatusCode::METHOD_NOT_ALLOWED, "")
        .into_response()
        .with_header("allow", "POST")
        .with_header("content-type", "text/html; charset=utf-8")
}
