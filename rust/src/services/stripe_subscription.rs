//! What a Stripe subscription says, and keeping our row and its items in step with it: shared by the
//! webhooks and by what the app itself changes in Stripe.

use laravel::model::create;
use laravel::time::Timestamp;
use serde_json::Value;

use crate::models::{Subscription, SubscriptionItem};
use crate::services::stripe::Stripe;

/// The price and quantity a subscription's row keeps, which one with several prices leaves out.
pub struct Price {
    pub id: Option<String>,
    pub quantity: Option<i32>,
}

impl Price {
    /// # Errors
    ///
    /// Fails when the subscription has no items.
    pub fn of(object: &Value) -> laravel::Result<Self> {
        Ok(match items(object)?.as_slice() {
            [item] => Self {
                id: text(&item["price"]["id"]),
                quantity: quantity(item),
            },
            _ => Self {
                id: None,
                quantity: None,
            },
        })
    }
}

/// Leaves the subscription with the payload's items and no others.
///
/// # Errors
///
/// Fails when the payload lacks an item's fields, or the items can't be written.
pub async fn sync_items(subscription: &Subscription, object: &Value) -> laravel::Result<()> {
    let kept = save_items(subscription, object).await?;
    subscription
        .items()
        .filter(SubscriptionItem::stripe_id.is_not_in(kept))
        .delete()
        .await?;

    Ok(())
}

/// Writes the payload's items over the subscription's own, and answers their ids.
///
/// # Errors
///
/// As [`sync_items`].
pub async fn save_items(subscription: &Subscription, object: &Value) -> laravel::Result<Vec<String>> {
    let mut saved = Vec::new();
    for item in items(object)? {
        let stripe_id = required(item, "id")?;
        SubscriptionItem::update_or_create(
            SubscriptionItem::subscription_id.eq(subscription.id) & SubscriptionItem::stripe_id.eq(stripe_id),
            create!(SubscriptionItem {
                stripe_product: required(&item["price"], "product")?,
                stripe_price: required(&item["price"], "id")?,
                quantity: quantity(item),
                ..
            }),
        )
        .await?;
        saved.push(stripe_id.to_owned());
    }

    Ok(saved)
}

/// `currentPeriodEnd()`: the latest end among the items we hold, which only Stripe knows. PHP asks
/// through the subscription's owner, and fails when they deleted their account.
///
/// # Errors
///
/// Fails when the items can't be read, or Stripe can't be asked or refuses.
pub async fn current_period_end(stripe: &Stripe, subscription: &Subscription) -> laravel::Result<Option<Timestamp>> {
    let mut latest = None;
    for item in subscription.items().get().await? {
        let item = stripe.subscription_item(&item.stripe_id).await?;
        latest = latest.max(timestamp(&item["current_period_end"]));
    }

    Ok(latest)
}

/// The subscription's items, of which Stripe always gives one at least.
///
/// # Errors
///
/// Fails when it has none.
pub fn items(object: &Value) -> laravel::Result<&Vec<Value>> {
    object["items"]["data"]
        .as_array()
        .filter(|items| !items.is_empty())
        .ok_or_else(|| laravel::Error::msg("The Stripe subscription has no items."))
}

fn quantity(item: &Value) -> Option<i32> {
    item["quantity"].as_i64().and_then(|quantity| quantity.try_into().ok())
}

/// A field Stripe always sends.
///
/// # Errors
///
/// Fails when it is missing.
pub fn required<'a>(object: &'a Value, field: &str) -> laravel::Result<&'a str> {
    object[field]
        .as_str()
        .ok_or_else(|| laravel::Error::msg(format!("The Stripe object has no `{field}`.")))
}

/// A text of Stripe's, none when there is none.
#[must_use]
pub fn text(value: &Value) -> Option<String> {
    value.as_str().map(str::to_owned)
}

/// A text of Stripe's, none when it is missing or empty.
#[must_use]
pub fn filled(value: &Value) -> Option<&str> {
    value.as_str().filter(|text| !text.is_empty())
}

/// A Unix time of Stripe's, none when there is none.
#[must_use]
pub fn timestamp(value: &Value) -> Option<Timestamp> {
    value.as_i64().and_then(|seconds| Timestamp::from_second(seconds).ok())
}
