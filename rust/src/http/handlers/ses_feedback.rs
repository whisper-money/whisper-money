//! `App\Http\Controllers\SesFeedbackController`: SES bounce and complaint feedback, delivered by SNS.
//!
//! Two things authorise a call: the signature in the URL (SNS posts to the exact URL the topic was
//! subscribed with) and the topic ARN in the body, which has to be ours. Everything else gets a
//! 200, ignored payloads included: a non-2xx makes SNS retry and eventually disable the
//! subscription, which would cost us the feedback entirely.

use laravel::console::{Console, command};
use laravel::http::client;
use laravel::prelude::*;
use laravel::time::ToSpan;
use serde_json::Value;
use url::Url;

use crate::config::services::Services;
use crate::enums::SuppressionReason;
use crate::models::{SuppressedEmailAddress, newsletter_recipient};

// @parity route:POST /api/ses/feedback
pub async fn store(request: Request) -> laravel::Result<Response> {
    // SNS posts `text/plain`, so the body is read as JSON whatever its content type.
    let payload: Value = request
        .content()
        .and_then(|body| serde_json::from_slice(body).ok())
        .unwrap_or(Value::Null);
    let topic_arn = Services::current().await?.ses_topic_arn.unwrap_or_default();

    if topic_arn.is_empty() || payload["TopicArn"].as_str() != Some(topic_arn.as_str()) {
        laravel::abort!(403);
    }

    match payload["Type"].as_str() {
        Some("SubscriptionConfirmation") => {
            confirm_subscription(payload["SubscribeURL"].as_str().unwrap_or_default()).await?;
        }
        Some("Notification") => {
            let message = payload["Message"]
                .as_str()
                .and_then(|message| serde_json::from_str(message).ok())
                .unwrap_or(Value::Null);
            suppress_recipients(&message).await?;
        }
        _ => {}
    }

    Ok(String::new().into_response())
}

/// Visiting the URL SNS sends is what activates the subscription. The host is checked first: the
/// URL comes from the request body, and fetching whatever it points at would be an SSRF hole. It is
/// parsed once, by the parser the HTTP client uses, and that same URL is what gets fetched.
async fn confirm_subscription(subscribe_url: &str) -> laravel::Result<()> {
    let Some(url) = sns_url(subscribe_url) else {
        let url = Url::parse(subscribe_url).ok();
        let host = url.as_ref().and_then(Url::host_str).unwrap_or_default();
        tracing::warn!(host, "Refused to confirm an SNS subscription from an unexpected URL");
        return Ok(());
    };

    client::get(url.as_str()).timeout(10.seconds()).await?;

    Ok(())
}

/// `subscribe_url` when it is `https` on an SNS host (`/^sns\.[a-z0-9-]+\.amazonaws\.com$/`),
/// without credentials or a port that could point it elsewhere.
fn sns_url(subscribe_url: &str) -> Option<Url> {
    let url = Url::parse(subscribe_url).ok()?;
    let region = url.host_str()?.strip_prefix("sns.")?.strip_suffix(".amazonaws.com")?;
    let is_region = !region.is_empty()
        && region
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-');

    (url.scheme() == "https"
        && is_region
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none())
    .then_some(url)
}

/// Only permanent bounces and complaints suppress, and a permanent bounce on a newsletter copy is
/// also recorded on it. Deliveries, transient and undetermined bounces are left alone: SES retries
/// the transient ones itself.
async fn suppress_recipients(message: &Value) -> laravel::Result<()> {
    let kind = message["notificationType"]
        .as_str()
        .or_else(|| message["eventType"].as_str());

    match kind {
        Some("Complaint") => {
            suppress_all(
                &message["complaint"]["complainedRecipients"],
                SuppressionReason::Complaint,
            )
            .await
        }
        Some("Bounce") if message["bounce"]["bounceType"] == "Permanent" => {
            suppress_all(&message["bounce"]["bouncedRecipients"], SuppressionReason::Bounce).await?;
            match message["mail"]["messageId"].as_str() {
                Some(id) if !id.is_empty() => newsletter_recipient::record_bounce(id).await,
                _ => Ok(()),
            }
        }
        _ => Ok(()),
    }
}

async fn suppress_all(recipients: &Value, reason: SuppressionReason) -> laravel::Result<()> {
    for recipient in recipients.as_array().into_iter().flatten() {
        let email = recipient["emailAddress"].as_str().unwrap_or_default();
        SuppressedEmailAddress::suppress(email, reason).await?;
    }

    Ok(())
}

/// Print the signed URL to subscribe to the SES bounce and complaint SNS topic.
// @parity command:ses:feedback-url
#[command("ses:feedback-url")]
pub async fn feedback_url(console: &mut Console) -> laravel::Result<()> {
    console.line(laravel::url::signed_route(store, ())?);

    Ok(())
}
