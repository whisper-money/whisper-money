//! `App\Actions\Subscription`: what the settings pages do to a subscription, with the calls Cashier
//! makes to Stripe for it.

use laravel::db;
use laravel::model::update;
use serde_json::Value;

use crate::actions::cashier_webhooks::{Price, items, required, sync_items};
use crate::models::{Subscription, User};
use crate::services::stripe::{Stripe, StripeError, borrowed};

/// The statuses of a payment that waits on the user: `Payment::validate()`.
const UNFINISHED_PAYMENT: [&str; 3] = ["requires_payment_method", "requires_action", REQUIRES_CONFIRMATION];

const REQUIRES_CONFIRMATION: &str = "requires_confirmation";

/// Ends the subscription now: `CancelSubscriptionNow`. A user Stripe doesn't know, a seeded
/// subscription, or one Stripe no longer has is cancelled here alone.
///
/// # Errors
///
/// Fails with a [`StripeError`] when Stripe can't be asked or refuses, which leaves the subscription
/// as it was, and when it can't be read or written.
pub async fn cancel_now(user: &User, subscription: &mut Subscription) -> laravel::Result<()> {
    if user.stripe_id.is_some() && !user.has_seeded_subscription().await? {
        let cancelled = Stripe::new()
            .cancel_subscription(&subscription.stripe_id, &[("prorate", "true")])
            .await;
        if let Err(error) = cancelled
            && !error.is_missing_resource()
        {
            return Err(error.into());
        }
    }

    subscription.mark_as_canceled().await
}

/// Reports an error of Stripe's, after which the user is asked to retry: `catch (ApiErrorException)`.
///
/// # Errors
///
/// Hands back an error that isn't Stripe's.
pub fn report_stripe_error(error: laravel::Error) -> laravel::Result<()> {
    if error.downcast_ref::<StripeError>().is_none() {
        return Err(error);
    }
    laravel::report(error);

    Ok(())
}

/// Takes back a cancellation still to come: `ResumeSubscription`. A trial keeps its end.
///
/// # Errors
///
/// Fails with a [`StripeError`] when Stripe can't be asked or refuses, and when the subscription
/// can't be written.
pub async fn resume(subscription: &mut Subscription) -> laravel::Result<()> {
    let resumed = Stripe::new()
        .update_subscription(
            &subscription.stripe_id,
            &[
                ("cancel_at_period_end", "false"),
                ("trial_end", &trial_end(subscription)),
            ],
        )
        .await?;

    update!(subscription {
        stripe_status: required(&resumed, "status")?,
        ends_at: None,
    })
    .await
}

/// Moves the subscription to another price and charges the difference right away: Cashier's
/// `swapAndInvoice()`. Answers the payment the user still has to finish, if the charge needs them.
///
/// Prices billed by usage (`clear_usage`, meters) are left out: no plan is.
///
/// # Errors
///
/// Fails with a [`StripeError`] when Stripe can't be asked or refuses, and when the subscription
/// can't be written.
pub async fn swap_and_invoice(subscription: &mut Subscription, price_id: &str) -> laravel::Result<Option<String>> {
    let stripe = Stripe::new();
    let current = stripe.subscription(&subscription.stripe_id, &[]).await?;

    // The new price's item comes first, and every other one is taken off.
    let mut params = vec![
        ("items[0][tax_rates]".to_owned(), String::new()),
        ("items[0][price]".to_owned(), price_id.to_owned()),
    ];
    if let Some(quantity) = subscription.quantity {
        params.push(("items[0][quantity]".to_owned(), quantity.to_string()));
    }
    let mut removed = 0;
    for item in items(&current)? {
        let index = if item["price"]["id"] == price_id {
            0
        } else {
            removed += 1;
            params.push((format!("items[{removed}][deleted]"), "true".to_owned()));
            removed
        };
        params.push((format!("items[{index}][id]"), required(item, "id")?.to_owned()));
    }
    for (name, value) in [
        ("payment_behavior", "default_incomplete"),
        ("proration_behavior", "always_invoice"),
        ("expand[0]", "latest_invoice.confirmation_secret"),
        ("cancel_at_period_end", "false"),
        ("trial_end", &trial_end(subscription)),
    ] {
        params.push((name.to_owned(), value.to_owned()));
    }
    let swapped = stripe
        .update_subscription(&subscription.stripe_id, &borrowed(&params))
        .await?;
    let price = Price::of(&swapped)?;
    let status = required(&swapped, "status")?;
    db::transaction(async |_| {
        let mut row = subscription.clone();
        update!(row {
            stripe_status: status,
            stripe_price: price.id.clone(),
            quantity: price.quantity,
            ends_at: None,
        })
        .await?;

        sync_items(&row, &swapped).await
    })
    .await?;
    subscription.refresh().await?;

    payment_to_finish(&stripe, subscription).await
}

/// `handlePaymentFailure()`: the payment of the last invoice, when it waits on the user. One that
/// only waits to be confirmed is confirmed here first.
async fn payment_to_finish(stripe: &Stripe, subscription: &mut Subscription) -> laravel::Result<Option<String>> {
    if !subscription.has_incomplete_payment() {
        return Ok(None);
    }

    let latest = stripe
        .subscription(&subscription.stripe_id, &["latest_invoice.payments"])
        .await?;
    let id = latest["latest_invoice"]["payments"]["data"]
        .as_array()
        .and_then(|payments| payments.last())
        .and_then(|payment| payment["payment"]["payment_intent"].as_str())
        .ok_or_else(|| laravel::Error::msg("The unpaid Stripe subscription has no payment to finish."))?;
    let mut payment = stripe.payment_intent(id, &[]).await?;

    if payment["status"] == REQUIRES_CONFIRMATION {
        payment = match stripe.confirm_payment_intent(id).await {
            // The card was declined.
            Err(StripeError::Api { status: 402, .. }) => payment,
            confirmed => confirmed?,
        };
        let confirmed = stripe.subscription(&subscription.stripe_id, &[]).await?;
        update!(subscription {
            stripe_status: required(&confirmed, "status")?
        })
        .await?;
        if !subscription.has_incomplete_payment() {
            return Ok(None);
        }
    }

    Ok(is_unfinished(&payment).then(|| id.to_owned()))
}

fn is_unfinished(payment: &Value) -> bool {
    payment["status"]
        .as_str()
        .is_some_and(|status| UNFINISHED_PAYMENT.contains(&status))
}

/// The end of the trial a change to the subscription keeps, or `now` without one.
fn trial_end(subscription: &Subscription) -> String {
    subscription
        .trial_ends_at
        .filter(|_| subscription.on_trial())
        .map_or_else(|| "now".to_owned(), |ends| ends.as_second().to_string())
}
