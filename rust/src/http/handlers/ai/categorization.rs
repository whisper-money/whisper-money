//! `CategorizationController`: the progress of a consent-triggered categorization backfill.

use laravel::prelude::*;
use serde_json::json;

use crate::jobs::ai::{CategorizationProgress, CategorizeUncategorizedTransactionsJob};
use crate::models::User;

/// The backfill's progress, or a `404` once it is gone.
// @parity route:GET /ai/categorization/{jobId}/status
pub async fn status(Authenticated(user): Authenticated<User>, Params(job_id): Params<String>) -> Response {
    match CategorizationProgress::get(&CategorizeUncategorizedTransactionsJob::cache_key(user.id, &job_id)).await {
        Some(progress) => Json(progress).into_response(),
        None => (StatusCode::NOT_FOUND, Json(json!({ "message": "Job not found." }))).into_response(),
    }
}
