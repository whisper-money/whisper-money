//! The billing emails Stripe's webhooks set off: a trial about to end, a yearly plan about to renew
//! and a subscription that is over (`App\Listeners\SendTrialEndingEmail`, `SendAnnualRenewalReminder`
//! and `SendSubscriptionCancelledEmail`).
//!
//! Stripe delivers a webhook again until it is answered, and may deliver it twice at once. The mail log
//! is what keeps an email from going out twice; the claims here only stop a second job being queued
//! before the first has run. A claim is handed back when its job can't be queued, so that Stripe's next
//! delivery gets another go.

use std::time::Duration;

use laravel::time::Timestamp;
use serde_json::Value;

use crate::config::mail::DripEmails;
use crate::enums::DripEmailType;
use crate::jobs::drip::{
    SendAnnualRenewalEmailJob, SendSubscriptionCancelledEmailJob, SendTrialEndingCanceledEmailJob,
    SendTrialEndingEmailJob,
};
use crate::models::concerns::SoftDeletes;
use crate::models::subscription::stripe_status;
use crate::models::{Subscription, User};
use crate::services::stripe_invoice::{InvoicePayload, line_interval};
use crate::services::stripe_subscription::{filled, timestamp};
use crate::support::php_cache::PhpValues;

/// How long one of Stripe's events is remembered.
const EVENT_CLAIMED_FOR: Duration = Duration::from_hours(24);

/// What someone who just left is given before we write to them.
const CANCELLED_EMAIL_DELAY: Duration = Duration::from_mins(60);

/// Long enough to outlive the delayed job, short enough that a user who subscribes and cancels again
/// later isn't swallowed by a stale claim.
const CANCELLED_CLAIMED_FOR: Duration = Duration::from_mins(120);

/// `customer.subscription.trial_will_end`, three days ahead: the date and the first charge, or, for a
/// trial already set to cancel, what stops that day and how to keep the plan. Nothing for a customer we
/// don't know or a payload without what the email quotes.
///
/// # Errors
///
/// Fails when the user can't be read or the email can't be queued.
pub async fn trial_will_end(payload: &Value) -> laravel::Result<()> {
    if !DripEmails::enabled().await? {
        return Ok(());
    }
    let subscription = &payload["data"]["object"];
    let (Some(user), Some(trial_ends_at)) = (
        customer(filled(&subscription["customer"])).await?,
        timestamp(&subscription["trial_end"]),
    ) else {
        return Ok(());
    };
    let claim = event_claim("trial-ending", payload);

    if subscription["cancel_at_period_end"] == true {
        let job = SendTrialEndingCanceledEmailJob { user, trial_ends_at };
        return queue_once(claim, EVENT_CLAIMED_FOR, job.dispatch()).await;
    }

    let item_price = &subscription["items"]["data"][0]["price"];
    let price = if item_price.is_null() {
        &subscription["plan"]
    } else {
        item_price
    };
    let amount_in_cents = price["unit_amount"].as_i64().or(price["amount"].as_i64()).unwrap_or(0);
    if amount_in_cents <= 0 {
        return Ok(());
    }

    let job = SendTrialEndingEmailJob {
        user,
        trial_ends_at,
        amount_in_cents,
        currency: price["currency"].as_str().unwrap_or("eur").to_owned(),
    };
    queue_once(claim, EVENT_CLAIMED_FOR, job.dispatch()).await
}

/// `invoice.upcoming`, when it renews a yearly plan for money. The invoice doesn't say whether the
/// subscription is set to cancel, so that is read from our copy of it; only an `active` one renews.
///
/// # Errors
///
/// Fails when the user or their subscription can't be read, or the email can't be queued.
pub async fn renewal_upcoming(payload: &Value) -> laravel::Result<()> {
    if !DripEmails::enabled().await? {
        return Ok(());
    }
    let object = &payload["data"]["object"];
    let invoice = InvoicePayload(object);
    let (Some(renews_at), Some(subscription_id)) = (yearly_renewal(object), invoice.subscription_id()) else {
        return Ok(());
    };
    if invoice.amount_due() <= 0 {
        return Ok(());
    }
    let Some(user) = customer(invoice.customer_id()).await? else {
        return Ok(());
    };
    let subscription = user
        .subscriptions()
        .filter(Subscription::stripe_id.eq(subscription_id))
        .first()
        .await?;
    if !subscription.is_some_and(|it| it.stripe_status == stripe_status::ACTIVE && !it.is_canceled()) {
        return Ok(());
    }

    let job = SendAnnualRenewalEmailJob {
        user,
        renews_at,
        amount_in_cents: invoice.amount_due(),
        currency: invoice.currency().unwrap_or("eur").to_owned(),
    };
    queue_once(
        event_claim("annual-renewal", payload),
        EVENT_CLAIMED_FOR,
        job.dispatch(),
    )
    .await
}

/// `customer.subscription.deleted`: an hour later we ask why, once ever per user. The job checks again
/// that they are still gone.
///
/// # Errors
///
/// Fails when the user or their mail log can't be read, or the email can't be queued.
pub async fn subscription_deleted(payload: &Value) -> laravel::Result<()> {
    if !DripEmails::enabled().await? {
        return Ok(());
    }
    let Some(user) = customer(filled(&payload["data"]["object"]["customer"])).await? else {
        return Ok(());
    };
    if user.has_received_email(DripEmailType::SubscriptionCancelled).await? {
        return Ok(());
    }

    // Keyed on the user, not the event: two subscriptions ending together are one goodbye.
    let claim = format!("subscription-cancelled:user:{}", user.id);
    let job = SendSubscriptionCancelledEmailJob { user };
    queue_once(
        Some(claim),
        CANCELLED_CLAIMED_FOR,
        job.dispatch().delay(CANCELLED_EMAIL_DELAY),
    )
    .await
}

/// When the yearly line of an upcoming invoice starts, which is the renewal. Not simply the first
/// line's: proration and one-off items start today.
fn yearly_renewal(invoice: &Value) -> Option<Timestamp> {
    let line = invoice["lines"]["data"]
        .as_array()?
        .iter()
        .find(|line| line_interval(line) == Some("year"))?;

    timestamp(&line["period"]["start"])
}

async fn customer(stripe_id: Option<&str>) -> laravel::Result<Option<User>> {
    let Some(stripe_id) = stripe_id else {
        return Ok(None);
    };

    User::query()
        .filter(User::stripe_id.eq(stripe_id) & User::not_deleted())
        .first()
        .await
}

fn event_claim(email: &str, payload: &Value) -> Option<String> {
    filled(&payload["id"]).map(|id| format!("{email}:stripe-event:{id}"))
}

/// Queues a job unless `claim` is already taken. An event without an id has nothing to claim.
async fn queue_once<T>(
    claim: Option<String>,
    claimed_for: Duration,
    dispatch: impl IntoFuture<Output = laravel::Result<T>, IntoFuture: Send> + Send,
) -> laravel::Result<()> {
    let Some(claim) = claim else {
        return dispatch.await.map(|_| ());
    };
    let cache = PhpValues::database()?;
    if !cache.claim(&claim, claimed_for).await? {
        return Ok(());
    }

    match dispatch.await {
        Ok(_) => Ok(()),
        Err(error) => {
            cache.release(&claim).await?;
            Err(error)
        }
    }
}
