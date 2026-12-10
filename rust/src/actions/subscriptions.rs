//! `App\Actions\Subscription`: what the settings pages do to a subscription.

use crate::models::{Subscription, User};

/// Ends the subscription now: `CancelSubscriptionNow`. A user Stripe doesn't know, or a seeded
/// subscription, is cancelled here alone. Returns whether it was cancelled.
///
/// TODO(D6): cancelling in Stripe (`cancelNow()`, with a `resource_missing` answer marked as
/// cancelled here) isn't ported. Such a subscription is left alone and `false` returned, which
/// callers answer as PHP answers a Stripe error: nothing changes and the user is asked to retry.
///
/// # Errors
///
/// Fails when the subscription can't be read or written.
pub async fn cancel_now(user: &User, subscription: &mut Subscription) -> laravel::Result<bool> {
    if user.stripe_id.is_some() && !user.has_seeded_subscription().await? {
        tracing::warn!(
            user_id = %user.id,
            subscription_id = subscription.id,
            "Cancelling a subscription in Stripe isn't ported yet: left alone"
        );

        return Ok(false);
    }

    subscription.mark_as_canceled().await?;

    Ok(true)
}
