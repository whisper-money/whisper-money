//! Whether an assistant is connected yet, polled by the dashboard's AI Connector notice while the user
//! connects one in another tab. It doesn't check the flag: switching it off must not strand someone
//! halfway through connecting.

use laravel::prelude::*;
use serde_json::{Value, json};

use crate::enums::OAuthScope;
use crate::models::User;
use crate::services::{ai_connector, connected_apps};

/// `app` is the latest connected app when it is one we can vouch for, so the screen never names an
/// assistant after whatever its registrant called it.
// @parity route:GET /dashboard/ai-connector/status
pub async fn show(Authenticated(user): Authenticated<User>) -> laravel::Result<Json<Value>> {
    if !ai_connector::has_connected(&user).await? {
        return Ok(Json(json!({ "connected": false, "app": null })));
    }

    let latest = connected_apps::for_user(&user, OAuthScope::Mcp)
        .await?
        .into_iter()
        .next();
    let app = latest.filter(|app| app.verified).map(|app| app.name);

    Ok(Json(json!({ "connected": true, "app": app })))
}
