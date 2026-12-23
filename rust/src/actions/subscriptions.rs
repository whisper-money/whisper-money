//! `App\Actions\Subscription`: what the settings pages do to a subscription, with the calls Cashier
//! makes to Stripe for it.

use laravel::db;
use laravel::model::update;
use laravel::time::{SignedDuration, Timestamp};
use serde_json::Value;

use crate::config::subscriptions::Subscriptions;
use crate::http::handlers::api_v1::enum_value;
use crate::models::subscription::BILLING_STATUSES;
use crate::models::{CancellationSurveyResponse, Subscription, User};
use crate::services::stripe::{Stripe, StripeError, borrowed};
use crate::services::stripe_subscription::{Price, current_period_end, items, required, sync_items, timestamp};
use crate::support::dates;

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
            Err(error) if error.is_card_refusal() => payment,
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

/// Cancels the way the cancel flow promises: the plan runs to the end of the trial or of the paid
/// period, and can be taken back until then ([`resume`]): `CancelAtPeriodEnd`.
///
/// Inside a pause there is no plan left to run and the period running now was voided, so it ends today. A
/// switch to monthly on record goes first: its schedule would make Stripe refuse the cancellation.
///
/// # Errors
///
/// Fails with a [`StripeError`] when Stripe can't be asked or refuses, and when the subscription can't
/// be read or written.
pub async fn cancel_at_period_end(
    subscription: &mut Subscription,
    response: &CancellationSurveyResponse,
) -> laravel::Result<()> {
    release_monthly_switch(subscription).await?;

    let stripe = Stripe::new();
    if subscription.is_paused() {
        // Stripe refuses to update a subscription once it has ended, so the reason goes on first.
        record_reason(&stripe, subscription, response).await;
        stripe
            .cancel_subscription(&subscription.stripe_id, &[("prorate", "true")])
            .await?;
        subscription.mark_as_canceled().await?;

        return clear_pause(subscription).await;
    }

    let canceled = stripe
        .update_subscription(&subscription.stripe_id, &[("cancel_at_period_end", "true")])
        .await?;
    let ends_at = if subscription.on_trial() {
        subscription.trial_ends_at
    } else {
        current_period_end(&stripe, subscription).await?
    };
    update!(subscription {
        stripe_status: required(&canceled, "status")?,
        ends_at: ends_at,
    })
    .await?;
    record_reason(&stripe, subscription, response).await;

    Ok(())
}

/// Copies the reason onto Stripe's `cancellation_details`, next to what its portal collected. The
/// user's own words stay in our database. Only bookkeeping: a failure is reported, never shown.
async fn record_reason(stripe: &Stripe, subscription: &Subscription, response: &CancellationSurveyResponse) {
    let details = [
        ("cancellation_details[feedback]", response.reason.stripe_feedback()),
        ("cancellation_details[comment]", &enum_value(response.reason)),
    ];
    if let Err(error) = stripe.update_subscription(&subscription.stripe_id, &details).await {
        laravel::report(error);
    }
}

/// Puts the cancel flow's discount on the subscription, and answers whether it did: a user has it once:
/// `ApplyRetentionCoupon`.
///
/// # Errors
///
/// Fails with a [`StripeError`] when Stripe can't be asked or refuses, which leaves the discount for the
/// user to take, and when the user or a setting can't be read or written.
pub async fn apply_retention_coupon(user: &User, subscription: &Subscription) -> laravel::Result<bool> {
    let coupon = Subscriptions::current().await?.retention_coupon;
    // Claimed before Stripe is asked, by an update only one request can win.
    let unclaimed = User::query().filter(User::id.eq(user.id) & User::retention_coupon_redeemed_at.is_null());
    let claimed = update!(unclaimed {
        retention_coupon_redeemed_at: Some(laravel::now().timestamp())
    })
    .await?;
    if claimed == 0 {
        return Ok(false);
    }

    let applied = Stripe::new()
        .update_subscription(&subscription.stripe_id, &[("discounts[0][coupon]", &coupon)])
        .await;
    if let Err(error) = applied {
        update!(User::query().filter(User::id.eq(user.id)) {
            retention_coupon_redeemed_at: None
        })
        .await?;

        return Err(error.into());
    }

    Ok(true)
}

/// How much longer an extended trial runs: `ExtendTrial::DAYS`.
pub const TRIAL_EXTENSION_DAYS: i64 = 14;

/// Whether the user may still have their trial extended on this subscription, as far as is known here:
/// `ExtendTrial::isAvailable()`.
///
/// # Errors
///
/// Fails when a setting or the subscription can't be read.
pub async fn can_extend_trial(user: &User, subscription: &Subscription) -> laravel::Result<bool> {
    Ok(user.trial_extended_at.is_none()
        && !user.cannot_use_stripe().await?
        && subscription.on_trial()
        && !subscription.has_pause())
}

/// When a trial would end once extended: the end of the day, as the checkout rounds it, so Stripe's
/// "days left" never reads one short.
#[must_use]
pub fn extended_trial_end(trial_ends_at: Timestamp) -> Timestamp {
    let day = dates::app_date(trial_ends_at + SignedDuration::from_hours(24 * TRIAL_EXTENSION_DAYS));

    dates::utc(day.at(23, 59, 59, 0))
}

/// Gives a trial two more weeks, once per user, ever, and answers its new end, or none when it can't be
/// extended: `ExtendTrial`. Nothing is prorated: there is nothing to bill until it ends. With
/// `reactivate`, the same update takes back a cancellation set for the trial's end.
///
/// # Errors
///
/// Fails with a [`StripeError`] when Stripe can't be asked or refuses, which leaves the extension for
/// the user to take, and when a row can't be read or written.
pub async fn extend_trial(
    user: &User,
    subscription: &mut Subscription,
    reactivate: bool,
) -> laravel::Result<Option<Timestamp>> {
    let Some(trial_ends_at) = subscription.trial_ends_at.map(extended_trial_end) else {
        return Ok(None);
    };
    if !can_extend_trial(user, subscription).await? {
        return Ok(None);
    }

    let unclaimed = User::query().filter(User::id.eq(user.id) & User::trial_extended_at.is_null());
    let claimed = update!(unclaimed {
        trial_extended_at: Some(laravel::now().timestamp())
    })
    .await?;
    if claimed == 0 {
        return Ok(None);
    }

    let trial_end = trial_ends_at.as_second().to_string();
    let mut changes = vec![("trial_end", trial_end.as_str()), ("proration_behavior", "none")];
    if reactivate {
        changes.push(("cancel_at_period_end", "false"));
    }
    let extended = match Stripe::new()
        .update_subscription(&subscription.stripe_id, &changes)
        .await
    {
        Ok(extended) => extended,
        Err(error) => {
            update!(User::query().filter(User::id.eq(user.id)) {
                trial_extended_at: None
            })
            .await?;

            return Err(error.into());
        }
    };

    if reactivate {
        update!(subscription {
            trial_ends_at: trial_ends_at,
            ends_at: None,
            stripe_status: required(&extended, "status")?,
        })
        .await?;
    } else {
        update!(subscription {
            trial_ends_at: trial_ends_at
        })
        .await?;
    }

    Ok(Some(trial_ends_at))
}

/// Pauses a paid monthly subscription from the end of the period paid for to the renewal `resumes_at`:
/// `PauseSubscription`. The subscription stays `active` in Stripe, which voids the invoices meanwhile.
///
/// # Errors
///
/// Fails with a [`StripeError`] when Stripe can't be asked or refuses, and when the subscription can't
/// be written.
pub async fn pause(
    subscription: &mut Subscription,
    starts_at: Timestamp,
    resumes_at: Timestamp,
) -> laravel::Result<()> {
    let collects_again = Subscription::stripe_resumes_at(resumes_at).as_second().to_string();
    Stripe::new()
        .update_subscription(
            &subscription.stripe_id,
            &[
                ("pause_collection[behavior]", "void"),
                ("pause_collection[resumes_at]", &collects_again),
            ],
        )
        .await?;

    update!(subscription {
        pause_starts_at: starts_at,
        pause_resumes_at: resumes_at,
    })
    .await
}

/// Takes a pause back before it ends: `ResumePausedSubscription`. One still to come is dropped, with
/// nothing charged.
///
/// Inside it, the period running now was voided, so the billing cycle restarts today and the month is
/// charged now. A declined card leaves the pause as it was, rather than a plan stuck past due.
///
/// # Errors
///
/// Fails with a [`StripeError`] when the card is refused, or Stripe can't be asked or refuses, and when
/// the subscription can't be written.
pub async fn resume_paused(subscription: &mut Subscription) -> laravel::Result<()> {
    let mut params = vec![("pause_collection", "")];
    if subscription.is_paused() {
        params.extend([
            ("billing_cycle_anchor", "now"),
            ("proration_behavior", "none"),
            ("payment_behavior", "error_if_incomplete"),
        ]);
    }
    Stripe::new()
        .update_subscription(&subscription.stripe_id, &params)
        .await?;

    clear_pause(subscription).await
}

async fn clear_pause(subscription: &mut Subscription) -> laravel::Result<()> {
    update!(subscription {
        pause_starts_at: None,
        pause_resumes_at: None,
    })
    .await
}

/// Moves a yearly subscriber onto the monthly price at their next renewal, and answers when that is:
/// `ScheduleSwitchToMonthly`. The year already paid for runs out untouched, with nothing invoiced now.
///
/// Stripe changes a price at the period's end through a schedule built from the subscription: the phase
/// running now, then one month at the monthly price, after which it releases the subscription and that
/// simply carries on. While it is attached Stripe refuses to change the cancellation, so whatever does
/// calls [`release_monthly_switch`] first.
///
/// # Errors
///
/// Fails with a [`StripeError`] when Stripe can't be asked or refuses, and when the subscription can't be
/// written. The schedule is taken off again: one the app has no record of would block a cancellation.
pub async fn schedule_monthly_switch(
    subscription: &mut Subscription,
    monthly_price: &str,
) -> laravel::Result<Timestamp> {
    let stripe = Stripe::new();
    let schedule = stripe
        .post(
            "/v1/subscription_schedules",
            &[("from_subscription", &subscription.stripe_id)],
        )
        .await?;
    let id = required(&schedule, "id")?;

    let switched = switch_at_renewal(&stripe, subscription, &schedule, monthly_price).await;
    if switched.is_err()
        && let Err(error) = stripe.release_schedule(id).await
    {
        laravel::report(error);
    }

    switched
}

async fn switch_at_renewal(
    stripe: &Stripe,
    subscription: &mut Subscription,
    schedule: &Value,
    monthly_price: &str,
) -> laravel::Result<Timestamp> {
    let running = &schedule["phases"][0];
    let (Some(starts_at), Some(switches_at)) = (timestamp(&running["start_date"]), timestamp(&running["end_date"]))
    else {
        return Err(laravel::Error::msg("Stripe made a schedule without its phase."));
    };

    let mut params = vec![
        ("end_behavior".to_owned(), "release".to_owned()),
        ("phases[0][start_date]".to_owned(), starts_at.as_second().to_string()),
        ("phases[0][end_date]".to_owned(), switches_at.as_second().to_string()),
        ("phases[1][duration][interval]".to_owned(), "month".to_owned()),
        ("phases[1][duration][interval_count]".to_owned(), "1".to_owned()),
        ("phases[1][proration_behavior]".to_owned(), "none".to_owned()),
    ];
    params.extend(phase_billing("phases[0]", running, None)?);
    params.extend(phase_billing("phases[1]", running, Some(monthly_price))?);
    stripe
        .update_schedule(required(schedule, "id")?, &borrowed(&params))
        .await?;

    update!(subscription {
        switches_to_monthly_at: switches_at
    })
    .await?;

    Ok(switches_at)
}

/// What a phase bills, copied from the one running now: the phases sent replace the schedule's, and
/// anything left out (the tax rates above all) would be dropped from the renewal. With a price, every
/// item moves to it.
fn phase_billing(phase: &str, running: &Value, price: Option<&str>) -> laravel::Result<Vec<(String, String)>> {
    let mut params = Vec::new();
    let running_items = running["items"]
        .as_array()
        .ok_or_else(|| laravel::Error::msg("Stripe made a schedule whose phase bills nothing."))?;
    for (index, item) in running_items.iter().enumerate() {
        let name = format!("{phase}[items][{index}]");
        let price = match price {
            Some(price) => price,
            None => id_of(&item["price"])?,
        };
        params.push((format!("{name}[price]"), price.to_owned()));
        params.push((
            format!("{name}[quantity]"),
            item["quantity"].as_i64().unwrap_or(1).to_string(),
        ));
        params.extend(tax_rates(&format!("{name}[tax_rates]"), &item["tax_rates"])?);
    }
    params.extend(tax_rates(
        &format!("{phase}[default_tax_rates]"),
        &running["default_tax_rates"],
    )?);
    if running["automatic_tax"]["enabled"] == true {
        params.push((format!("{phase}[automatic_tax][enabled]"), "true".to_owned()));
    }

    Ok(params)
}

fn tax_rates(name: &str, rates: &Value) -> laravel::Result<Vec<(String, String)>> {
    rates
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .map(|(index, rate)| Ok((format!("{name}[{index}]"), id_of(rate)?.to_owned())))
        .collect()
}

/// The id of a Stripe reference, expanded or not.
fn id_of(reference: &Value) -> laravel::Result<&str> {
    match reference.as_str() {
        Some(id) => Ok(id),
        None => required(reference, "id"),
    }
}

/// Takes off the schedule a switch to monthly put on the subscription, which stays as it is now:
/// `ReleaseMonthlySwitch`. The schedule stays attached through the first monthly month too, so this runs
/// for any switch on record, past or still to come.
///
/// # Errors
///
/// Fails with a [`StripeError`] when Stripe can't be asked or refuses, and when the subscription can't be
/// written.
pub async fn release_monthly_switch(subscription: &mut Subscription) -> laravel::Result<()> {
    if !subscription.has_monthly_switch() {
        return Ok(());
    }

    let stripe = Stripe::new();
    let current = stripe.subscription(&subscription.stripe_id, &[]).await?;
    if !current["schedule"].is_null() {
        stripe.release_schedule(id_of(&current["schedule"])?).await?;
    }

    update!(subscription {
        switches_to_monthly_at: None
    })
    .await
}

/// Takes `past_due` or `active` from Stripe as it stands now: `syncBillingStatusFromStripe()`.
///
/// The webhooks copy the status of every update in the order they arrive, which isn't the order Stripe
/// made them in: one from before a renewal failed, landing late, sets the subscription back to `active`.
/// Any other status is left to the event that brings it, so a cancellation is never half written here.
///
/// # Errors
///
/// Fails with a [`StripeError`] when Stripe can't be asked or refuses, and when the subscription can't be
/// written.
pub async fn sync_billing_status(stripe: &Stripe, subscription: &mut Subscription) -> laravel::Result<()> {
    let current = stripe.subscription(&subscription.stripe_id, &[]).await?;
    let Some(status) = current["status"]
        .as_str()
        .filter(|status| BILLING_STATUSES.contains(status) && *status != subscription.stripe_status)
    else {
        return Ok(());
    };

    update!(subscription { stripe_status: status }).await
}

/// The end of the trial a change to the subscription keeps, or `now` without one.
fn trial_end(subscription: &Subscription) -> String {
    subscription
        .trial_ends_at
        .filter(|_| subscription.on_trial())
        .map_or_else(|| "now".to_owned(), |ends| ends.as_second().to_string())
}
