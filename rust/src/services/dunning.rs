//! Our own dunning, in place of Stripe's "card payment failed" email and its 3D Secure one: what
//! `App\Listeners\SyncFailedInvoicesFromStripe` does with each webhook. It keeps [`FailedInvoice`]
//! in step with Stripe and queues the first email of the sequence; the reminders come from
//! `email:payment-failed-reminders`, which reads only these rows.
//!
//! Only renewals and first charges of a subscription we know are dunned, and only for an amount: a
//! free invoice or a one-off one never gets here.

use std::time::Duration;

use laravel::db::{Condition, values};
use laravel::model::{FoundOrCreated, create, update};

use crate::config::mail::DripEmails;
use crate::config::subscriptions::Subscriptions;
use crate::enums::DunningStep;
use crate::jobs::drip::{SendPaymentActionRequiredEmailJob, SendPaymentFailedEmailJob};
use crate::models::concerns::SoftDeletes;
use crate::models::{FailedInvoice, Subscription, User};
use crate::services::stripe_invoice::InvoicePayload;
use crate::support::dates::now_seconds;

/// The first email waits this long, for two reasons: Stripe sends `invoice.payment_action_required`
/// alongside the failure when the bank wants a confirmation, which must replace the "declined"
/// email; and the subscription's own update to `past_due` may land after the invoice's event, and a late
/// `invoice.paid` with it.
const FIRST_EMAIL_DELAY: Duration = Duration::from_mins(10);

const DUNNED_BILLING_REASONS: [&str; 2] = ["subscription_cycle", "subscription_create"];

/// `invoice.payment_failed`: opens the row, which every retry updates, and queues the first email.
///
/// # Errors
///
/// Fails when the rows can't be read or written, or the email can't be queued.
pub async fn record_failure(invoice: InvoicePayload<'_>) -> laravel::Result<()> {
    let Some((failed_invoice, is_new)) = sync_open_row(invoice).await? else {
        return Ok(());
    };

    // A redelivered first failure still gets its email; a later retry's failure doesn't restart the
    // sequence. A row first seen on a later retry starts it.
    if is_new || invoice.attempt_count() <= 1 {
        queue_first_email(failed_invoice).await?;
    }

    Ok(())
}

/// `invoice.payment_action_required`: marks the bank asking for a 3D Secure confirmation, and
/// queues the email that asks for it instead.
///
/// # Errors
///
/// As [`record_failure`].
pub async fn record_action_required(invoice: InvoicePayload<'_>) -> laravel::Result<()> {
    if invoice.is_on_session_checkout() {
        return Ok(());
    }
    let Some((mut failed_invoice, _)) = sync_open_row(invoice).await? else {
        return Ok(());
    };

    let action_required_at = match failed_invoice.action_required_at {
        Some(at) => at,
        None => now_seconds()?,
    };
    let payment_intent_id = invoice
        .payment_intent()
        .await
        .or_else(|| failed_invoice.payment_intent_id.clone());
    update!(failed_invoice {
        action_required_at: Some(action_required_at),
        payment_intent_id: payment_intent_id,
    })
    .await?;

    queue_first_email(failed_invoice).await
}

/// A paid, voided or written-off invoice closes its row: nothing is chased after that.
///
/// # Errors
///
/// Fails when the row can't be written.
pub async fn resolve_invoice(stripe_invoice_id: &str) -> laravel::Result<()> {
    resolve(FailedInvoice::stripe_invoice_id.eq(stripe_invoice_id)).await
}

/// A deleted subscription closes the rows of all its invoices.
///
/// # Errors
///
/// Fails when the rows can't be written.
pub async fn resolve_subscription(stripe_subscription_id: &str) -> laravel::Result<()> {
    resolve(FailedInvoice::stripe_subscription_id.eq(stripe_subscription_id)).await
}

async fn resolve(rows: Condition) -> laravel::Result<()> {
    FailedInvoice::query()
        .filter(FailedInvoice::open() & rows)
        .update_values(values! { resolved_at: now_seconds()? })
        .await?;

    Ok(())
}

/// The email for where `invoice` is, for whoever owes it: `SendDunningEmailJob::for()`. A payment
/// the bank holds for 3D Secure is not fixed by a new card, so it is asked to be confirmed.
///
/// # Errors
///
/// Fails when the email can't be queued.
pub async fn queue_email(
    invoice: FailedInvoice,
    user: User,
    step: DunningStep,
    delay: Duration,
) -> laravel::Result<()> {
    if invoice.action_required_at.is_some() {
        SendPaymentActionRequiredEmailJob { user, invoice, step }
            .dispatch()
            .delay(delay)
            .await?;
    } else {
        SendPaymentFailedEmailJob { user, invoice, step }
            .dispatch()
            .delay(delay)
            .await?;
    }

    Ok(())
}

async fn queue_first_email(invoice: FailedInvoice) -> laravel::Result<()> {
    if !DripEmails::enabled().await? {
        return Ok(());
    }
    let Some(user) = invoice.user().first().await? else {
        return Ok(());
    };

    queue_email(invoice, user, DunningStep::First, FIRST_EMAIL_DELAY).await
}

/// The row for a dunned invoice, created on its first failure (and whether it was just now) and
/// brought up to date on every later one. None for an invoice we don't dun, and for one already
/// closed, which an event out of order must not reopen.
async fn sync_open_row(invoice: InvoicePayload<'_>) -> laravel::Result<Option<(FailedInvoice, bool)>> {
    let Some((stripe_invoice_id, subscription)) = dunned_subscription(invoice).await? else {
        return Ok(None);
    };
    let attempt_count = u16::try_from(invoice.attempt_count())?;
    let currency = match invoice.currency() {
        Some(currency) => currency.to_owned(),
        None => Subscriptions::current().await?.currency,
    };

    let row = FailedInvoice::first_or_create(
        FailedInvoice::stripe_invoice_id.eq(stripe_invoice_id),
        create!(FailedInvoice {
            user_id: subscription.user_id,
            stripe_subscription_id: subscription.stripe_id.clone(),
            amount_due: u32::try_from(invoice.amount_due())?,
            currency: currency,
            billing_interval: invoice.billing_interval().map(str::to_owned),
            is_first_charge_after_trial: invoice.starts_after_trial(&subscription),
            attempt_count: attempt_count,
            first_failed_at: invoice.first_failed_at(now_seconds()?),
            next_payment_attempt_at: invoice.next_payment_attempt_at(),
            ..
        }),
    )
    .found_or_created()
    .await?;

    let mut failed_invoice = match row {
        FoundOrCreated::Created(created) => return Ok(Some((created, true))),
        FoundOrCreated::Found(found) if !found.is_open() => return Ok(None),
        FoundOrCreated::Found(found) => found,
    };
    // A late redelivery of an earlier retry must not wind the count back.
    if attempt_count >= failed_invoice.attempt_count {
        update!(failed_invoice {
            attempt_count: attempt_count,
            next_payment_attempt_at: invoice.next_payment_attempt_at(),
        })
        .await?;
    }

    Ok(Some((failed_invoice, false)))
}

/// The id of a dunned invoice and the local subscription it bills: a renewal or first charge with an
/// amount, still owed, of a subscription that belongs to the customer we know.
async fn dunned_subscription(invoice: InvoicePayload<'_>) -> laravel::Result<Option<(&str, Subscription)>> {
    let is_dunned = invoice.amount_due() > 0
        && invoice.is_open()
        && invoice
            .billing_reason()
            .is_some_and(|reason| DUNNED_BILLING_REASONS.contains(&reason));
    let (true, Some(id), Some(customer_id), Some(subscription_id)) = (
        is_dunned,
        invoice.id(),
        invoice.customer_id(),
        invoice.subscription_id(),
    ) else {
        return Ok(None);
    };

    let Some(user) = User::query()
        .filter(User::stripe_id.eq(customer_id) & User::not_deleted())
        .first()
        .await?
    else {
        return Ok(None);
    };

    Ok(Subscription::query()
        .filter(Subscription::user_id.eq(user.id) & Subscription::stripe_id.eq(subscription_id))
        .first()
        .await?
        .map(|subscription| (id, subscription)))
}
