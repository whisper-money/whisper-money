//! `AchievementController` and `AchievementsResource`, `AchievementTrackResource`,
//! `AchievementResource`.

use laravel::prelude::*;
use serde_json::{Value, json};

use crate::models::User;
use crate::services::achievements::progress;

/// The whole medal catalog, grouped into tracks, earned or not, unpaginated: it is small and fixed.
// @parity route:GET /api/v1/achievements
// @parity api-resource:App\Http\Resources\V1\AchievementsResource
// @parity api-resource:App\Http\Resources\V1\AchievementTrackResource
// @parity api-resource:App\Http\Resources\V1\AchievementResource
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
