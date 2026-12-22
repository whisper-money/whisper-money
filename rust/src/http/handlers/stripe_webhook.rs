//! Cashier's `WebhookController` and its `VerifyWebhookSignature` middleware: what Stripe tells us
//! about our customers, authorised by the signature it puts on each call.
//!
//! Stripe sends an event again until it gets a 2xx, and may send it twice anyway, so everything
//! done here leaves the same rows when done again.

use hmac::{Hmac, KeyInit, Mac};
use laravel::prelude::*;
use serde_json::Value;
use sha2::Sha256;
use subtle::ConstantTimeEq;

use crate::actions::cashier_webhooks::{self, Outcome};
use crate::config::cashier::Cashier;
use crate::events::{WebhookHandled, WebhookReceived};

// @parity route:POST /stripe/webhook
pub async fn store(request: Request) -> laravel::Result<Response> {
    let body = request.content().map(|body| &body[..]).unwrap_or_default();
    let config = Cashier::current().await?;
    if let Some(secret) = &config.webhook_secret {
        let header = request.header("Stripe-Signature").unwrap_or_default();
        let now = laravel::now().timestamp().as_second();
        verify_signature(body, header, secret, config.webhook_tolerance, now)
            .map_err(|message| laravel::abort_with(403, message))?;
    }

    let payload: Value = serde_json::from_slice(body)?;
    let Some(event) = payload["type"].as_str().map(str::to_owned) else {
        return Err(laravel::Error::msg("The Stripe webhook has no event type."));
    };

    WebhookReceived {
        payload: payload.clone(),
    }
    .dispatch()
    .await?;

    let answer = match cashier_webhooks::handle(&event, &payload["data"]["object"]).await? {
        Outcome::Unhandled => return Ok(String::new().into_response()),
        Outcome::Handled => "Webhook Handled",
        Outcome::Expired => "",
    };
    WebhookHandled { payload }.dispatch().await?;

    Ok(answer.into_response())
}

/// `Stripe\WebhookSignature::verifyHeader()`: whether `header` (`t=<seconds>,v1=<signature>`, with
/// one `v1` per active secret) signs `payload` with `secret`, no longer than `tolerance` seconds
/// from `now` (0 for no limit). The error is the SDK's message.
fn verify_signature(payload: &[u8], header: &str, secret: &str, tolerance: i64, now: i64) -> Result<(), &'static str> {
    let parts = || header.split(',').filter_map(|item| item.split_once('='));

    let timestamp = parts()
        .find(|(scheme, _)| *scheme == "t")
        .and_then(|(_, timestamp)| timestamp.parse::<i64>().ok())
        .filter(|timestamp| *timestamp >= 0)
        .ok_or("Unable to extract timestamp and signatures from header")?;
    let mut signatures = parts()
        .filter(|(scheme, _)| scheme.trim() == "v1")
        .map(|(_, signature)| signature)
        .peekable();
    if signatures.peek().is_none() {
        return Err("No signatures found with expected scheme");
    }

    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("HMAC takes a key of any length");
    mac.update(format!("{timestamp}.").as_bytes());
    mac.update(payload);
    let expected = hex::encode(mac.finalize().into_bytes());
    if !signatures.any(|signature| bool::from(signature.as_bytes().ct_eq(expected.as_bytes()))) {
        return Err("No signatures found matching the expected signature for payload");
    }

    if tolerance > 0 && now.abs_diff(timestamp) > tolerance.unsigned_abs() {
        return Err("Timestamp outside the tolerance zone");
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::verify_signature;

    const SECRET: &str = "whsec_test";
    const PAYLOAD: &[u8] = br#"{"id":"evt_1","type":"customer.updated"}"#;
    /// `hash_hmac('sha256', '1700000000.'.$payload, 'whsec_test')`, by PHP.
    const SIGNATURE: &str = "5e6005533826afa159bf0e201c6106c2e28132df99e12387322341eba0c702a8";

    fn verify(header: &str, tolerance: i64, now: i64) -> Result<(), &'static str> {
        verify_signature(PAYLOAD, header, SECRET, tolerance, now)
    }

    #[test]
    fn a_signature_php_makes_is_accepted() {
        assert_eq!(
            verify(&format!("t=1700000000,v1={SIGNATURE}"), 300, 1_700_000_300),
            Ok(())
        );
        // While a secret is rolled over, Stripe signs with both.
        let both = format!("t=1700000000,v1={}, v1={SIGNATURE},v0=x", "0".repeat(64));
        assert_eq!(verify(&both, 300, 1_700_000_000), Ok(()));
        assert_eq!(
            verify(&format!("t=1700000000,v1={SIGNATURE}"), 0, 1_900_000_000),
            Ok(())
        );
    }

    #[test]
    fn anything_else_is_refused() {
        let unreadable = Err("Unable to extract timestamp and signatures from header");
        let mismatch = Err("No signatures found matching the expected signature for payload");

        assert_eq!(verify("", 300, 1_700_000_000), unreadable);
        assert_eq!(
            verify(&format!("t=soon,v1={SIGNATURE}"), 300, 1_700_000_000),
            unreadable
        );
        assert_eq!(
            verify(&format!("t=1700000000,v0={SIGNATURE}"), 300, 1_700_000_000),
            Err("No signatures found with expected scheme")
        );
        assert_eq!(verify("t=1700000000,v1=", 300, 1_700_000_000), mismatch);
        assert_eq!(
            verify(&format!("t=1700000001,v1={SIGNATURE}"), 300, 1_700_000_000),
            mismatch
        );
        for now in [1_700_000_301, 1_699_999_699] {
            assert_eq!(
                verify(&format!("t=1700000000,v1={SIGNATURE}"), 300, now),
                Err("Timestamp outside the tolerance zone")
            );
        }
    }
}
