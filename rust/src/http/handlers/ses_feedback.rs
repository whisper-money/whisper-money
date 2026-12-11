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

use crate::config::services::Services;
use crate::enums::SuppressionReason;
use crate::mail::suppression::{self, SuppressedEmailAddress};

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
/// URL comes from the request body, and fetching whatever it points at would be an SSRF hole.
async fn confirm_subscription(subscribe_url: &str) -> laravel::Result<()> {
    let (scheme, host) = scheme_and_host(subscribe_url);
    if scheme != "https" || !is_sns_host(host) {
        tracing::warn!(host, "Refused to confirm an SNS subscription from an unexpected URL");
        return Ok(());
    }

    client::get(subscribe_url).timeout(10.seconds()).await?;

    Ok(())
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
                Some(id) if !id.is_empty() => suppression::record_newsletter_bounce(id).await,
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

/// `parse_url()`'s scheme and host.
fn scheme_and_host(url: &str) -> (&str, &str) {
    let Some((scheme, rest)) = url.split_once("://") else {
        return ("", "");
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = authority.rsplit_once('@').map_or(authority, |(_, host)| host);

    (scheme, host.split(':').next().unwrap_or_default())
}

/// `/^sns\.[a-z0-9-]+\.amazonaws\.com$/`.
fn is_sns_host(host: &str) -> bool {
    host.strip_prefix("sns.")
        .and_then(|rest| rest.strip_suffix(".amazonaws.com"))
        .is_some_and(|region| {
            !region.is_empty()
                && region
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        })
}

/// Print the signed URL to subscribe to the SES bounce and complaint SNS topic.
// @parity command:ses:feedback-url
#[command("ses:feedback-url")]
pub async fn feedback_url(console: &mut Console) -> laravel::Result<()> {
    console.line(laravel::url::signed_route(store, ())?);

    Ok(())
}
