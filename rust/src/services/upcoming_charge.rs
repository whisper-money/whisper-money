//! What Stripe will charge for a subscription's next invoice: `App\Services\Subscriptions\UpcomingCharge`.
//! It is the amount due on Stripe's preview of it, so a promotion code, a coupon or a tax is quoted as
//! charged rather than the price's list amount.

use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::http::middleware::finished;
use crate::models::{Subscription, User};
use crate::services::stripe::Stripe;
use crate::support::cache_store::SerializedValues;

/// How long a preview is kept: the trial's banner asks on every page of its last week.
const CACHED_FOR: Duration = Duration::from_hours(6);

/// How long a failed one is, so an outage doesn't slow every page.
const RETRY_AFTER: Duration = Duration::from_mins(10);

/// An amount in the currency's minor unit, and the currency as Stripe writes it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Charge {
    pub amount: i64,
    pub currency: String,
}

/// The next charge, or none when Stripe couldn't preview it or nothing is due (a 100% code): either way
/// there is no figure worth quoting.
///
/// # Errors
///
/// Fails when the cache can't be read or written. A Stripe that can't be asked is reported.
pub async fn of(user: &User, subscription: &Subscription) -> laravel::Result<Option<Charge>> {
    let cached = SerializedValues::database()?.array(&cache_key(subscription)).await?;
    let invoice = match cached {
        Some(mut cached) => cached["invoice"].take(),
        None => preview(user, subscription).await?,
    };

    worth_quoting(invoice)
}

/// [`of`], asked of Stripe even when a preview is kept, for an email sent once: a code applied since the
/// last page view counts.
///
/// # Errors
///
/// As [`of`].
pub async fn fresh(user: &User, subscription: &Subscription) -> laravel::Result<Option<Charge>> {
    worth_quoting(preview(user, subscription).await?)
}

fn worth_quoting(invoice: Value) -> laravel::Result<Option<Charge>> {
    Ok(serde_json::from_value::<Option<Charge>>(invoice)?.filter(|charge| charge.amount > 0))
}

fn cache_key(subscription: &Subscription) -> String {
    format!("upcoming-charge:{}", subscription.id)
}

/// Asks Stripe, and keeps what it says where and as PHP does.
async fn preview(user: &User, subscription: &Subscription) -> laravel::Result<Value> {
    // Kept though the reader leaves while Stripe hangs, or every page after would hang too.
    let (user, subscription) = (user.clone(), subscription.clone());
    finished(async move {
        let invoice = preview_invoice(&user, &subscription).await.unwrap_or_else(|error| {
            laravel::report(error);
            Value::Null
        });
        let lifetime = if invoice.is_null() { RETRY_AFTER } else { CACHED_FOR };
        SerializedValues::database()?
            .put_array(&cache_key(&subscription), &json!({ "invoice": invoice }), lifetime)
            .await?;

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
