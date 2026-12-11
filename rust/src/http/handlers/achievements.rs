//! `App\Http\Controllers\AchievementController`: the progress screen, every medal a reader has
//! earned and every one still to come.

use laravel::inertia::{self, Page};
use laravel::prelude::*;

use crate::models::User;
use crate::services::achievements::progress;

// @parity route:GET /progress
// @parity inertia:achievements/index
pub async fn index(Authenticated(user): Authenticated<User>) -> laravel::Result<Page> {
    Ok(inertia::render("achievements/index", progress::for_user(&user).await?))
}
