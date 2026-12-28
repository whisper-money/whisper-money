//! An invoice as Stripe's webhooks send it: `App\Services\Stripe\InvoicePayload` and
//! `InvoicePaymentIntentResolver`.

use laravel::time::Timestamp;
use serde_json::Value;

use crate::http::handlers::is_empty_value;
use crate::models::Subscription;
use crate::services::stripe::Stripe;
use crate::services::stripe_subscription::{filled, timestamp};

/// A billing period at least this long is a yearly one, for a line that carries no price, which is
/// how newer versions of Stripe's API send it: the shortest year is 365 days, the longest month 31.
const MIN_YEARLY_PERIOD_SECONDS: i64 = 300 * 86_400;

/// A renewal this close to the trial's end is the first charge after the trial.
const TRIAL_END_TOLERANCE_SECONDS: u64 = 86_400;

/// The invoice object of a webhook's payload.
#[derive(Clone, Copy)]
pub struct InvoicePayload<'a>(pub &'a Value);

impl<'a> InvoicePayload<'a> {
    #[must_use]
    pub fn id(self) -> Option<&'a str> {
        filled(&self.0["id"])
    }

    #[must_use]
    pub fn customer_id(self) -> Option<&'a str> {
        filled(&self.0["customer"])
    }

    #[must_use]
    pub fn subscription_id(self) -> Option<&'a str> {
        filled(or(
            &self.0["subscription"],
            &self.0["parent"]["subscription_details"]["subscription"],
        ))
    }

    #[must_use]
    pub fn amount_due(self) -> i64 {
        self.0["amount_due"].as_i64().unwrap_or(0)
    }

    #[must_use]
    pub fn currency(self) -> Option<&'a str> {
        self.0["currency"].as_str()
    }

    #[must_use]
    pub fn billing_reason(self) -> Option<&'a str> {
        filled(&self.0["billing_reason"])
    }

    /// Whether Stripe still wants the money. A payload from before the invoice was paid or voided
    /// says `open`; one redelivered late says so too, which is why the rows are also closed by the
    /// events that settle them.
    #[must_use]
    pub fn is_open(self) -> bool {
        self.0["status"].is_null() || self.0["status"] == "open"
    }

    #[must_use]
    pub fn attempt_count(self) -> i64 {
        self.0["attempt_count"].as_i64().unwrap_or(1)
    }

    #[must_use]
    pub fn next_payment_attempt_at(self) -> Option<Timestamp> {
        timestamp(&self.0["next_payment_attempt"])
    }

    /// When the charge first failed: `now` for the first attempt, the moment the invoice was
    /// finalized (and first charged) for one first seen on a later retry, so the reminders keep
    /// Stripe's calendar.
    #[must_use]
    pub fn first_failed_at(self, now: Timestamp) -> Timestamp {
        timestamp(&self.0["status_transitions"]["finalized_at"])
            .filter(|_| self.attempt_count() > 1)
            .unwrap_or(now)
    }

    /// `month` or `year`, as its first line is billed.
    #[must_use]
    pub fn billing_interval(self) -> Option<&'a str> {
        line_interval(&self.0["lines"]["data"][0])
    }

    /// Whether the invoice is the renewal that starts the first paid period after a trial. The one
    /// that creates the subscription is not: with a trial it is the free one, without one there was
    /// no trial to speak of.
    #[must_use]
    pub fn starts_after_trial(self, subscription: &Subscription) -> bool {
        let period_start = or(&self.0["lines"]["data"][0]["period"]["start"], &self.0["period_end"]).as_i64();

        self.billing_reason() == Some("subscription_cycle")
            && period_start
                .zip(subscription.trial_ends_at)
                .is_some_and(|(start, trial_end)| start.abs_diff(trial_end.as_second()) <= TRIAL_END_TOLERANCE_SECONDS)
    }

    /// The first invoice of a subscription started through Cashier's Checkout, which tags it until
    /// that invoice is paid: the customer is on the page that asks for the bank's confirmation, so
    /// an email would only repeat it. A renewal is never on-session, whatever the tag says.
    #[must_use]
    pub fn is_on_session_checkout(self) -> bool {
        self.billing_reason() == Some("subscription_create")
            && (!is_empty_value(&self.0["metadata"]["is_on_session_checkout"])
                || !is_empty_value(&self.0["parent"]["subscription_details"]["metadata"]["is_on_session_checkout"]))
    }

    /// The payment the bank holds: the one the payload names, or the one Stripe says pays the
    /// invoice, which newer versions of its API leave out of the payload. None when Stripe can't be
    /// asked, which is reported.
    pub async fn payment_intent(self) -> Option<String> {
        let named = if self.0["payment_intent"].is_null() {
            latest_payment_intent(&self.0["payments"]["data"])
        } else {
            filled(&self.0["payment_intent"])
        };
        if let Some(named) = named {
            return Some(named.to_owned());
        }

        let params = [("invoice", self.0["id"].as_str()?), ("limit", "10")];
        match Stripe::new().get("/v1/invoice_payments", &params).await {
            Ok(payments) => latest_payment_intent(&payments["data"]).map(str::to_owned),
            Err(error) => {
                laravel::report(error);
                None
            }
        }
    }
}

/// `InvoicePayload::lineInterval()`: `month` or `year` for a subscription's line. Older versions of
/// the API put the price on the line; newer ones only send its id, so the length of the period
/// decides instead.
#[must_use]
pub fn line_interval(line: &Value) -> Option<&str> {
    if let Some(interval) = or(&line["price"]["recurring"]["interval"], &line["plan"]["interval"]).as_str() {
        return Some(interval);
    }

    let period = &line["period"];
    match period["end"].as_i64().unwrap_or(0) - period["start"].as_i64().unwrap_or(0) {
        ..=0 => None,
        MIN_YEARLY_PERIOD_SECONDS.. => Some("year"),
        _ => Some("month"),
    }
}

/// The payment of the open attempt if there is one, of the newest otherwise.
fn latest_payment_intent(payments: &Value) -> Option<&str> {
    let payments = payments.as_array()?;
    let latest = payments
        .iter()
        .rfind(|payment| payment["status"] == "open")
        .or(payments.last())?;

    filled(&latest["payment"]["payment_intent"])
}

/// PHP's `$value ?? $fallback`.
fn or<'a>(value: &'a Value, fallback: &'a Value) -> &'a Value {
    if value.is_null() { fallback } else { value }
}
