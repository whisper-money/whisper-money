//! The in-app reminder that a free trial is about to end: `App\Services\Subscriptions\TrialEndingBanner`.
//!
//! It only shows 7, 3 and 1 days before the trial ends, in the user's own calendar, and closing it hides
//! it until the next of those days, on every device. A trial set to cancel gets it without a charge to
//! quote: what stops, and the way to keep the plan.

use std::time::Duration;

use laravel::model::update;
use laravel::time::civil::Date;
use serde_json::{Value, json};

use crate::config::subscriptions::Subscriptions;
use crate::http::middleware::finished;
use crate::models::{Subscription, User};
use crate::services::stripe::Stripe;
use crate::services::{subscribed_plan, trial_progress};
use crate::support::php_cache::PhpValues;

/// The days left at which the banner comes back, smallest first.
const THRESHOLDS: [i32; 3] = [1, 3, 7];

/// How long Stripe's preview of the first invoice is kept: the banner asks on every page of the trial's
/// last week.
const INVOICE_CACHED_FOR: Duration = Duration::from_secs(6 * 60 * 60);

/// How long a failed preview is, so an outage doesn't slow every page.
const RETRY_AFTER: Duration = Duration::from_secs(10 * 60);

/// What the banner says to the user, or none when it doesn't show: `for()`.
///
/// # Errors
///
/// Fails when the subscription, a setting, the cache or the transactions can't be read. A Stripe that
/// can't be asked is reported, and the charge is left out.
pub async fn shown_to(user: &User) -> laravel::Result<Option<Value>> {
    let Some((subscription, reminder)) = due(user).await? else {
        return Ok(None);
    };

    let canceled = subscription.on_grace_period();
    // A trial set to cancel makes no case for the plan, so nothing is counted for it.
    let (charge, stats) = if canceled {
        (None, Value::Null)
    } else {
        (
            first_charge(user, &subscription).await?,
            trial_progress::cached(user, &subscription).await?,
        )
    };

    Ok(Some(json!({
        "daysLeft": reminder.days_left,
        "threshold": reminder.threshold,
        "trialEndsOn": reminder.trial_ends_on.to_string(),
        "dismissalKey": reminder.dismissal_key(),
        "canceled": canceled,
        "charge": charge,
        "stats": stats,
    })))
}

/// Hides the banner until the next threshold: `dismiss()`. Only the key of the banner showing now is
/// taken, so a tab left open across a threshold can't close the next one before the user has seen it.
///
/// # Errors
///
/// As [`shown_to`], and when the user can't be written.
pub async fn dismiss(user: &mut User, dismissal_key: &str) -> laravel::Result<()> {
    if shown_to(user)
        .await?
        .is_some_and(|banner| banner["dismissalKey"] == dismissal_key)
    {
        update!(user {
            trial_banner_dismissed_for: Some(dismissal_key.to_owned())
        })
        .await?;
    }

    Ok(())
}

/// One of the moments the banner shows at.
struct Reminder {
    trial_ends_on: Date,
    days_left: i32,
    threshold: i32,
}

impl Reminder {
    /// Keyed on the trial too, so a second trial later starts with nothing dismissed.
    fn dismissal_key(&self) -> String {
        format!("{}:{}", self.trial_ends_on, self.threshold)
    }
}

/// The user's trial and the reminder due on it, unless they closed that one.
async fn due(user: &User) -> laravel::Result<Option<(Subscription, Reminder)>> {
    if !Subscriptions::current().await?.enabled {
        return Ok(None);
    }
    let Some(subscription) = user.default_subscription().await?.filter(Subscription::on_trial) else {
        return Ok(None);
    };
    let (Some(trial_ends_at), Some(started_at)) = (subscription.trial_ends_at, subscription.created_at) else {
        return Ok(None);
    };

    let day_of = |at: laravel::time::Timestamp| at.to_zoned_datetime(user.local_timezone()).date();
    let trial_ends_on = day_of(trial_ends_at);
    let days_left = (trial_ends_on - user.local_today()).get_days();
    let Some(threshold) = threshold_for(days_left, (trial_ends_on - day_of(started_at)).get_days()) else {
        return Ok(None);
    };
    let reminder = Reminder {
        trial_ends_on,
        days_left,
        threshold,
    };
    if user.trial_banner_dismissed_for.as_deref() == Some(&reminder.dismissal_key()) || user.cannot_use_stripe().await?
    {
        return Ok(None);
    }

    Ok(Some((subscription, reminder)))
}

/// The threshold the remaining days fall under. One the trial started inside is never reached, so a
/// 7-day trial is first reminded at 3 days rather than the moment it starts.
fn threshold_for(days_left: i32, days_at_start: i32) -> Option<i32> {
    THRESHOLDS
        .into_iter()
        .find(|threshold| days_left <= *threshold)
        .filter(|threshold| days_at_start > *threshold)
}

/// What the first charge will be: what Stripe's upcoming invoice is due for, so a promotion code or a tax
/// is quoted as charged, over the period of the price paid. None when either is unknown, and the banner
/// then names the date alone.
async fn first_charge(user: &User, subscription: &Subscription) -> laravel::Result<Option<Value>> {
    let Some(plan) = subscribed_plan::of(user, subscription).await? else {
        return Ok(None);
    };
    let invoice = upcoming_invoice(user, subscription).await?;
    // Nothing due (a 100% code) is no charge to warn about.
    let Some(amount) = invoice["amount"].as_i64().filter(|amount| *amount > 0) else {
        return Ok(None);
    };

    Ok(Some(json!({
        "amount": amount,
        "currency": invoice["currency"].as_str().unwrap_or_default().to_uppercase(),
        "period": plan["billing_period"],
    })))
}

/// Stripe's preview of the invoice the trial ends with, or `null`. Cached where and as PHP does.
async fn upcoming_invoice(user: &User, subscription: &Subscription) -> laravel::Result<Value> {
    let cache = PhpValues::database()?;
    let key = format!("trial-first-charge:{}", subscription.id);
    if let Some(mut cached) = cache.array(&key).await? {
        return Ok(cached["invoice"].take());
    }

    // Kept though the reader leaves while Stripe hangs, or every page after would hang too.
    let (user, subscription) = (user.clone(), subscription.clone());
    finished(async move {
        let invoice = preview_invoice(&user, &subscription).await.unwrap_or_else(|error| {
            laravel::report(error);
            Value::Null
        });
        let lifetime = if invoice.is_null() {
            RETRY_AFTER
        } else {
            INVOICE_CACHED_FOR
        };
        cache.put_array(&key, &json!({ "invoice": invoice }), lifetime).await?;

        Ok(invoice)
    })
    .await?
}

/// Cashier's `Subscription::upcomingInvoice()`: `null` for a cancelled subscription, a user Stripe doesn't
/// know and a preview it refuses to make.
async fn preview_invoice(user: &User, subscription: &Subscription) -> laravel::Result<Value> {
    let Some(customer) = user.stripe_id.as_deref().filter(|_| !subscription.is_canceled()) else {
        return Ok(Value::Null);
    };
    let preview = match Stripe::new()
        .post(
            "/v1/invoices/create_preview",
            &[("customer", customer), ("subscription", &subscription.stripe_id)],
        )
        .await
    {
        Err(error) if error.is_invalid_request() => return Ok(Value::Null),
        preview => preview?,
    };
    if preview["customer"] != customer {
        return Err(laravel::Error::msg("Stripe previewed another customer's invoice."));
    }

    Ok(json!({
        "amount": preview["amount_due"].as_i64().unwrap_or(0),
        "currency": preview["currency"].as_str().unwrap_or_default(),
    }))
}
