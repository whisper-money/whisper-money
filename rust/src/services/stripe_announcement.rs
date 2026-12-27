//! What the team's Discord channel hears of a Stripe webhook: the embeds
//! `App\Listeners\PostStripeEventToDiscord` builds.

use laravel::time::tz::TimeZone;
use serde_json::{Value, json};

use crate::services::stripe_customer::label;
use crate::services::stripe_subscription::{filled, timestamp};
use crate::support::money;

const GREEN: u32 = 0x57_F287;
const BLUE: u32 = 0x58_65F2;
const RED: u32 = 0xED_4245;
const ORANGE: u32 = 0xFE_E75C;

/// The embed for a webhook of type `event`, or none for one not worth a message.
pub async fn embed(event: &str, payload: &Value) -> Option<Value> {
    let object = &payload["data"]["object"];

    if event.starts_with("invoice.") {
        invoice_embed(event, object).await
    } else if event.starts_with("customer.subscription.") {
        subscription_embed(event, object, &payload["data"]["previous_attributes"]).await
    } else {
        None
    }
}

async fn subscription_embed(event: &str, object: &Value, previous: &Value) -> Option<Value> {
    let (title, color) = match event {
        "customer.subscription.created" => ("🎉 New subscription", GREEN),
        "customer.subscription.deleted" => ("👋 Subscription cancelled", RED),
        "customer.subscription.updated" => update_heading(object, previous)?,
        _ => return None,
    };

    let mut fields = vec![
        field("Customer", &label(filled(&object["customer"])).await, true),
        field("Status", object["status"].as_str().unwrap_or("unknown"), true),
    ];
    if let Some(plan) = plan_label(object) {
        fields.push(field("Plan", &plan, true));
    }
    if let Some(changes) = change_summary(object, previous) {
        fields.push(field("Changed", &changes, false));
    }
    if let Some(reason) = object["cancellation_details"]["reason"].as_str() {
        fields.push(field("Cancellation reason", &reason.replace('_', " "), false));
    }
    if object["cancel_at_period_end"] == true
        && let Some(end) = day_and_time(&object["current_period_end"])
    {
        fields.push(field("Ends at", &end, true));
    }
    if object["status"] == "trialing"
        && let Some(end) = day_and_time(&object["trial_end"])
    {
        fields.push(field("Trial ends", &end, true));
    }
    fields.push(field("Subscription", object["id"].as_str().unwrap_or("unknown"), false));

    Some(json!({ "title": title, "color": color, "fields": fields }))
}

/// How to announce an update, or none when it isn't worth it: Stripe sends one for many trivial
/// changes, so only a new status, a new plan, or a cancellation scheduled or reverted are.
fn update_heading(object: &Value, previous: &Value) -> Option<(&'static str, u32)> {
    if changed(previous, "cancel_at_period_end") {
        return Some(if object["cancel_at_period_end"] == true {
            ("🗓️ Cancellation scheduled", ORANGE)
        } else {
            ("♻️ Cancellation reverted", BLUE)
        });
    }
    if changed(previous, "status") {
        return Some(("🔄 Subscription status changed", BLUE));
    }

    plan_changed(previous).then_some(("🔄 Plan changed", BLUE))
}

/// Only payments that succeeded or failed are announced. Stripe sends `invoice.paid` alongside
/// `payment_succeeded` for the same charge, so any other event would announce it twice.
async fn invoice_embed(event: &str, object: &Value) -> Option<Value> {
    let (title, color, amount) = match event {
        "invoice.payment_succeeded" => ("💰 Payment succeeded", GREEN, &object["amount_paid"]),
        "invoice.payment_failed" => ("⚠️ Payment failed", RED, &object["amount_due"]),
        _ => return None,
    };
    let amount = amount.as_i64().filter(|amount| *amount != 0)?;

    let customer = match filled(&object["customer_email"]) {
        Some(email) => email.to_owned(),
        None => label(filled(&object["customer"])).await,
    };
    let mut fields = vec![
        field("Amount", &money::format(amount, currency(object)), true),
        field("Customer", &customer, true),
    ];
    if let Some(number) = filled(&object["number"]) {
        fields.push(field("Invoice", number, true));
    }
    if let Some(subscription) = filled(&object["subscription"]) {
        fields.push(field("Subscription", subscription, false));
    }

    Some(json!({ "title": title, "color": color, "fields": fields }))
}

/// What changed, from Stripe's own account of the previous values.
fn change_summary(object: &Value, previous: &Value) -> Option<String> {
    let mut lines = Vec::new();

    if changed(previous, "status") {
        let status = |of: &Value| of["status"].as_str().unwrap_or("unknown").to_owned();
        lines.push(format!("Status: {} → {}", status(previous), status(object)));
    }
    if plan_changed(previous) {
        let new = plan_label(object).unwrap_or_else(|| "updated".to_owned());
        lines.push(match plan_label(previous) {
            Some(old) if old != new => format!("Plan: {old} → {new}"),
            _ => format!("Plan: {new}"),
        });
    }

    (!lines.is_empty()).then(|| lines.join("\n"))
}

/// `€3.99 / month`, from a subscription or from its previous values. Reads the price of its first
/// item, or the older `plan` Stripe still sends.
fn plan_label(source: &Value) -> Option<String> {
    let price = [&source["items"]["data"][0]["price"], &source["plan"]]
        .into_iter()
        .find(|price| !price.is_null())
        .filter(|price| price.is_object())?;
    let amount = price["unit_amount"].as_i64().or(price["amount"].as_i64())?;
    let label = money::format(amount, currency(price));

    let recurring = Some(&price["recurring"])
        .filter(|recurring| recurring.is_object())
        .unwrap_or(price);
    let Some(interval) = recurring["interval"].as_str() else {
        return Some(label);
    };

    Some(match recurring["interval_count"].as_i64() {
        Some(count) if count > 1 => format!("{label} / {count} {interval}s"),
        _ => format!("{label} / {interval}"),
    })
}

fn currency(object: &Value) -> &str {
    object["currency"].as_str().unwrap_or("usd")
}

fn changed(previous: &Value, attribute: &str) -> bool {
    previous.get(attribute).is_some()
}

fn plan_changed(previous: &Value) -> bool {
    changed(previous, "items") || changed(previous, "plan")
}

/// Carbon's `toDayDateTimeString()` of a Unix time of Stripe's (`Thu, Dec 25, 1975 2:15 PM`).
fn day_and_time(value: &Value) -> Option<String> {
    timestamp(value).map(|at| {
        at.to_zoned_datetime(TimeZone::UTC)
            .strftime("%a, %b %-d, %Y %-I:%M %p")
            .to_string()
    })
}

fn field(name: &str, value: &str, inline: bool) -> Value {
    json!({ "name": name, "value": value, "inline": inline })
}
