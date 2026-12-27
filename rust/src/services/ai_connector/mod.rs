//! `App\Services\AiConnector\ConnectorNotice`: the system dashboard's notice for people who never used
//! the AI Connector, a finding about their own spending and how to connect an assistant to ask about
//! it. The finding is computed here; nothing is sent to any AI.
//!
//! Gone for good once the user connects an assistant or dismisses it.

use laravel::model::update;
use serde_json::{Value, json};

use crate::config::accounts::Accounts;
use crate::enums::{AccessTokenType, OAuthScope};
use crate::models::{McpToolCall, PersonalAccessToken, User};
use crate::services::connected_apps;
use crate::services::dashboards::setup;
use crate::support::dates::now_seconds;

mod spending_rise;

/// The notice's content, `{oauth_url, finding}`, or `None` when there is none to draw. `finding` is
/// null when nothing rose clearly: the notice then asks a sample question (`for`).
///
/// # Errors
///
/// Fails when the user's data or the rates can't be read.
pub async fn notice_for(user: &User) -> laravel::Result<Option<Value>> {
    if !is_offered_to(user).await? || has_another_nudge(user).await? {
        return Ok(None);
    }

    Ok(Some(json!({
        "oauth_url": crate::http::app_url("/mcp/oauth").await?,
        "finding": spending_rise::for_user(user).await?,
    })))
}

/// Whether the user ever set the connector up, working or not. Three places, because none is
/// complete: the tool call log misses the calls refused to free users, an OAuth app leaves a token
/// even once revoked, and a personal token never goes through OAuth.
///
/// # Errors
///
/// Fails when the calls or the tokens can't be read.
pub async fn has_connected(user: &User) -> laravel::Result<bool> {
    if McpToolCall::query()
        .filter(McpToolCall::user_id.eq(user.id))
        .exists()
        .await?
        || connected_apps::has_ever_connected(user, OAuthScope::Mcp).await?
    {
        return Ok(true);
    }

    let tokens = PersonalAccessToken::query()
        .filter(PersonalAccessToken::held_by(user))
        .get()
        .await?;

    Ok(tokens
        .iter()
        .any(|token| AccessTokenType::opens_mcp(&token.ability_list())))
}

/// Puts the notice away for good.
///
/// # Errors
///
/// Fails when the user can't be saved.
pub async fn dismiss(user: &mut User) -> laravel::Result<()> {
    let now = now_seconds()?;

    update!(user {
        ai_connector_notice_dismissed_at: Some(now)
    })
    .await
}

async fn is_offered_to(user: &User) -> laravel::Result<bool> {
    let accounts = Accounts::current().await?;

    Ok(user.ai_connector_notice_dismissed_at.is_none()
        && !user.is_demo_account(&accounts)
        && !user.is_press_account(&accounts)
        && !has_connected(user).await?)
}

/// One nudge at a time: "Finish setting up" and the first-dashboard cards go first.
async fn has_another_nudge(user: &User) -> laravel::Result<bool> {
    Ok(setup::first_dashboard_state(user).await?.is_some() || setup::setup_checklist(user).await?.is_some())
}
