//! `App\Http\Controllers\OpenBanking`: connecting a bank through Enable Banking.
//!
//! TODO(D2a part 2): the connections settings page, the account mapping screens and the API-key
//! providers' connect routes.

pub mod authorization;
pub mod callback;
pub mod institutions;

use serde_json::json;

use crate::services::banking::TransientFailure;

/// The `503` a request the provider failed to serve gets, with the message under `key`.
fn unavailable(key: &str) -> laravel::http::Response {
    use laravel::prelude::*;

    (
        StatusCode::SERVICE_UNAVAILABLE,
        Json(json!({ key: TransientFailure::user_message() })),
    )
        .into_response()
}
