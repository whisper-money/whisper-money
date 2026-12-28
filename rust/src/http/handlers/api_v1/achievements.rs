//! The user's medals, over the public API.

use laravel::prelude::*;
use serde_json::{Value, json};

use crate::models::User;
use crate::services::achievements::progress;

/// The whole medal catalog, grouped into tracks, earned or not, unpaginated: it is small and fixed.
pub async fn index(Authenticated(user): Authenticated<User>) -> laravel::Result<Json<Value>> {
    let progress = progress::for_user(&user).await?;
    let overview = &progress["overview"];

    Ok(Json(json!({
        "data": {
            "currency": progress["currency"],
            "unlocked": overview["unlocked"],
            "total": overview["total"],
            "streak": overview["streak"],
            "latest": overview["latest"],
            "tracks": progress["tracks"],
        },
    })))
}
