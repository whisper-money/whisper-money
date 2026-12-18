//! `App\Services\Discord\DiscordWebhook`: posts a message and its embeds to a Discord webhook,
//! trimming embed text that would break Discord's limits. A failed post is logged, never raised: a
//! report that can't reach the channel must not fail the command that built it.

use laravel::http::client;
use serde_json::{Map, Value};

/// Discord's caps on an embed's description and on a field's value. Exceeding either makes Discord
/// reject the whole request.
const DESCRIPTION_LIMIT: usize = 4096;
const FIELD_VALUE_LIMIT: usize = 1024;

/// `send()`: `content` and `embeds` to `webhook_url`, skipped with a warning when there is no URL.
///
/// # Errors
///
/// Fails only when the request can't be built; a refused or unreachable post is logged.
pub async fn send(webhook_url: Option<&str>, content: &str, embeds: Vec<Value>) -> laravel::Result<()> {
    let Some(webhook_url) = webhook_url.filter(|url| !url.trim().is_empty()) else {
        tracing::warn!("Discord webhook URL not configured, skipping message.");
        return Ok(());
    };

    let mut payload = Map::new();
    if !content.is_empty() {
        payload.insert("content".to_owned(), Value::String(content.to_owned()));
    }
    if !embeds.is_empty() {
        payload.insert("embeds".to_owned(), Value::Array(within_limits(embeds)));
    }

    match client::post(webhook_url).json(Value::Object(payload)).send().await {
        Ok(response) if response.failed() => {
            tracing::warn!(status = response.status().as_u16(), body = %response.text(), "Discord webhook request failed.");
        }
        Ok(_) => {}
        Err(error) => tracing::warn!(exception = error.to_string(), "Discord webhook request failed."),
    }

    Ok(())
}

/// `withinLimits()`: losing the tail of a legend beats losing the whole report, and the warning
/// says which text needs shortening.
fn within_limits(mut embeds: Vec<Value>) -> Vec<Value> {
    for embed in &mut embeds {
        if let Some(Value::String(description)) = embed.get_mut("description") {
            *description = trim(description, DESCRIPTION_LIMIT, "description");
        }
        if let Some(Value::Array(fields)) = embed.get_mut("fields") {
            for field in fields {
                let label = field["name"].as_str().unwrap_or_default().to_owned();
                if let Some(Value::String(value)) = field.get_mut("value") {
                    *value = trim(value, FIELD_VALUE_LIMIT, &label);
                }
            }
        }
    }

    embeds
}

fn trim(text: &str, limit: usize, label: &str) -> String {
    let length = text.chars().count();
    if length <= limit {
        return text.to_owned();
    }
    tracing::warn!(label, length, limit, "Discord embed text trimmed to fit the limit.");

    format!("{}…", text.chars().take(limit - 1).collect::<String>())
}
