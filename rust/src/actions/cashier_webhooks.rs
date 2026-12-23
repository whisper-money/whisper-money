//! What Cashier does with the webhooks it handles (`Laravel\Cashier\Http\Controllers\
//! WebhookController`'s `handle*` methods): keeps `subscriptions`, `subscription_items` and the
//! user's billing columns in step with Stripe. An event about a customer we don't know changes
//! nothing.
//!
//! Each does the same again when Stripe sends its event again. A subscription and its items are
//! written together, which PHP doesn't do: here a client that hangs up stops the request half way,
//! and a subscription left without items would never get them from the same event.

use laravel::db;
use laravel::model::{create, update};
use laravel::time::{Dates, Timestamp};
use serde_json::Value;

use crate::http::handlers::php_empty;
use crate::models::subscription::stripe_status;
use crate::models::{Subscription, SubscriptionItem, User};
use crate::services::stripe::Stripe;

/// `setMaxNetworkRetries()`: how often a request made for a webhook is sent again.
pub const NETWORK_RETRIES: u32 = 3;

/// What came of an event, which decides the answer Stripe gets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Cashier has no method for the event's type.
    Unhandled,
    Handled,
    /// The subscription's first payment never came, so its row was removed.
    Expired,
}

/// Acts on an event of type `event` about `object`.
///
/// `invoice.payment_action_required` changes nothing here: Cashier's own email about it is off
/// (`cashier.payment_notification`), and the app's dunning takes its place.
///
/// # Errors
///
/// Fails when the payload lacks what the event always has, Stripe can't be asked, or the database
/// can't be read or written.
pub async fn handle(event: &str, object: &Value) -> laravel::Result<Outcome> {
    match event {
        "customer.subscription.created" => subscription_created(object).await?,
        "customer.subscription.updated" => return subscription_updated(object).await,
        "customer.subscription.deleted" => subscription_deleted(object).await?,
        "customer.updated" => sync_default_payment_method(&object["id"]).await?,
        "payment_method.automatically_updated" => sync_default_payment_method(&object["customer"]).await?,
        "customer.deleted" => customer_deleted(object).await?,
        "invoice.payment_action_required" => {}
        "invoice.payment_succeeded" => invoice_paid(object).await?,
        _ => return Ok(Outcome::Unhandled),
    }

    Ok(Outcome::Handled)
}

/// `Cashier::findBillable()`: the user Stripe knows as `customer`, one who deleted their account
/// included.
///
/// # Errors
///
/// Fails when the user can't be read.
pub async fn billable(customer: &Value) -> laravel::Result<Option<User>> {
    let Some(customer) = customer.as_str().filter(|customer| !customer.is_empty()) else {
        return Ok(None);
    };

    User::query().filter(User::stripe_id.eq(customer)).first().await
}

/// `handleCustomerSubscriptionCreated`. A subscription already here is left as it is: the event may
/// come after the ones that changed it.
async fn subscription_created(object: &Value) -> laravel::Result<()> {
    let Some(mut user) = billable(&object["customer"]).await? else {
        return Ok(());
    };

    let stripe_id = required(object, "id")?;
    if find(&user, stripe_id).await?.is_none() {
        let price = Price::of(object)?;
        let status = required(object, "status")?;
        let created = db::transaction(async |_| {
            let subscription = create!(Subscription {
                user_id: user.id,
                r#type: subscription_type(object),
                stripe_id,
                stripe_status: status,
                stripe_price: price.id.clone(),
                quantity: price.quantity,
                trial_ends_at: timestamp(&object["trial_end"]),
            })
            .await?;

            save_items(&subscription, object).await
        })
        .await;

        match created {
            // An update of the same subscription, sent at the same time, got here first. PHP writes
            // this older event over it.
            Err(error) if db::is_unique_violation(&error) && find(&user, stripe_id).await?.is_some() => {}
            created => {
                created?;
            }
        }
    }

    if user.trial_ends_at.is_some() {
        update!(user { trial_ends_at: None }).await?;
    }

    Ok(())
}

/// `handleCustomerSubscriptionUpdated`, which also creates a subscription whose first event never
/// came.
async fn subscription_updated(object: &Value) -> laravel::Result<Outcome> {
    let Some(user) = billable(&object["customer"]).await? else {
        return Ok(Outcome::Handled);
    };

    let stripe_id = required(object, "id")?;
    let subscription = find(&user, stripe_id).await?;

    if object["status"] == stripe_status::INCOMPLETE_EXPIRED {
        if let Some(subscription) = subscription {
            subscription.items().delete().await?;
            subscription.delete().await?;
        }

        return Ok(Outcome::Expired);
    }

    let price = Price::of(object)?;
    let trial_ends_at = match object.get("trial_end") {
        Some(trial_end) => timestamp(trial_end),
        None => subscription
            .as_ref()
            .and_then(|subscription| subscription.trial_ends_at),
    };
    let ends_at = if !php_empty(&object["cancel_at_period_end"]) {
        match trial_ends_at.filter(|ends| ends.is_future()) {
            Some(trial_ends_at) => Some(trial_ends_at),
            None => current_period_end(subscription.as_ref()).await?,
        }
    } else {
        timestamp(&object["cancel_at"]).or_else(|| timestamp(&object["canceled_at"]))
    };

    db::transaction(async |_| {
        let subscription = match subscription.clone() {
            Some(mut subscription) => {
                let status = object["status"]
                    .as_str()
                    .map_or_else(|| subscription.stripe_status.clone(), str::to_owned);
                update!(subscription {
                    stripe_price: price.id.clone(),
                    quantity: price.quantity,
                    trial_ends_at: trial_ends_at,
                    ends_at: ends_at,
                    stripe_status: status,
                })
                .await?;
                subscription
            }
            None => {
                create!(Subscription {
                    user_id: user.id,
                    r#type: subscription_type(object),
                    stripe_id,
                    stripe_status: required(object, "status")?,
                    stripe_price: price.id.clone(),
                    quantity: price.quantity,
                    trial_ends_at: trial_ends_at,
                    ends_at: ends_at,
                })
                .await?
            }
        };

        sync_items(&subscription, object).await
    })
    .await?;

    Ok(Outcome::Handled)
}

/// `handleCustomerSubscriptionDeleted`: the subscription is over, its trial too.
async fn subscription_deleted(object: &Value) -> laravel::Result<()> {
    let Some(user) = billable(&object["customer"]).await? else {
        return Ok(());
    };

    if let Some(mut subscription) = find(&user, required(object, "id")?).await? {
        end_now(&mut subscription).await?;
    }

    Ok(())
}

/// `handleCustomerDeleted`: every subscription is over, and the user is no longer a customer.
async fn customer_deleted(object: &Value) -> laravel::Result<()> {
    let Some(mut user) = billable(&object["id"]).await? else {
        return Ok(());
    };

    for mut subscription in user.subscriptions().get().await? {
        end_now(&mut subscription).await?;
    }

    update!(user {
        stripe_id: None,
        trial_ends_at: None,
        pm_type: None,
        pm_last_four: None,
    })
    .await?;

    Ok(())
}

/// `skipTrial()->markAsCanceled()`.
async fn end_now(subscription: &mut Subscription) -> laravel::Result<()> {
    update!(subscription { trial_ends_at: None }).await?;
    subscription.mark_as_canceled().await
}

/// `updateDefaultPaymentMethodFromStripe()`: the card shown in billing, which is the customer's
/// default payment method, an old-style source, or none.
async fn sync_default_payment_method(customer: &Value) -> laravel::Result<()> {
    let Some(mut user) = billable(customer).await? else {
        return Ok(());
    };
    let stripe_id = user.stripe_id.clone().unwrap_or_default();

    let customer = stripe()
        .customer(
            &stripe_id,
            &["default_source", "invoice_settings.default_payment_method"],
        )
        .await?;
    let method = &customer["invoice_settings"]["default_payment_method"];
    let source = &customer["default_source"];

    let (pm_type, pm_last_four) = if !method.is_null() {
        if method["customer"] != stripe_id.as_str() {
            return Err(laravel::Error::msg(format!(
                "The payment method `{}` does not belong to this customer `{stripe_id}`.",
                method["id"].as_str().unwrap_or_default()
            )));
        }
        let kind = method["type"].as_str().unwrap_or_default();
        let brand = if kind == "card" {
            text(&method["card"]["brand"])
        } else {
            text(&method["type"])
        };
        (brand, text(&method[kind]["last4"]))
    } else {
        match source["object"].as_str() {
            None => (None, None),
            Some("card") => (text(&source["brand"]), text(&source["last4"])),
            Some("bank_account") => (Some("Bank Account".to_owned()), text(&source["last4"])),
            Some("source") => (
                text(&source["card"]["brand"]).or_else(|| text(&source["type"])),
                text(&source["card"]["last4"]),
            ),
            // Cashier fills in nothing for any other kind of source.
            Some(_) => return Ok(()),
        }
    };

    update!(user {
        pm_type: pm_type,
        pm_last_four: pm_last_four,
    })
    .await?;

    Ok(())
}

/// `handleInvoicePaymentSucceeded`: the first invoice of a checkout is paid, so the mark that kept
/// its payment on the page is taken off the subscription.
async fn invoice_paid(object: &Value) -> laravel::Result<()> {
    let details = &object["parent"]["subscription_details"];
    let on_session = !php_empty(&object["metadata"]["is_on_session_checkout"])
        || !php_empty(&details["metadata"]["is_on_session_checkout"]);
    let Some(subscription) = details["subscription"].as_str().filter(|_| on_session) else {
        return Ok(());
    };

    if billable(&object["customer"]).await?.is_some() {
        stripe()
            .update_subscription(subscription, &[("metadata[is_on_session_checkout]", "")])
            .await?;
    }

    Ok(())
}

/// The price and quantity a subscription's row keeps, which one with several prices leaves out.
pub(super) struct Price {
    pub(super) id: Option<String>,
    pub(super) quantity: Option<i32>,
}

impl Price {
    pub(super) fn of(object: &Value) -> laravel::Result<Self> {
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
pub(super) async fn sync_items(subscription: &Subscription, object: &Value) -> laravel::Result<()> {
    let kept = save_items(subscription, object).await?;
    subscription
        .items()
        .filter(SubscriptionItem::stripe_id.is_not_in(kept))
        .delete()
        .await?;

    Ok(())
}

/// Writes the payload's items over the subscription's own, and answers their ids.
async fn save_items(subscription: &Subscription, object: &Value) -> laravel::Result<Vec<String>> {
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
async fn current_period_end(subscription: Option<&Subscription>) -> laravel::Result<Option<Timestamp>> {
    let Some(subscription) = subscription else {
        return Ok(None);
    };

    let stripe = stripe();
    let mut latest = None;
    for item in subscription.items().get().await? {
        let item = stripe.subscription_item(&item.stripe_id).await?;
        latest = latest.max(timestamp(&item["current_period_end"]));
    }

    Ok(latest)
}

fn stripe() -> Stripe {
    Stripe::new().retrying(NETWORK_RETRIES)
}

async fn find(user: &User, stripe_id: &str) -> laravel::Result<Option<Subscription>> {
    user.subscriptions()
        .filter(Subscription::stripe_id.eq(stripe_id))
        .first()
        .await
}

/// The subscription's name in the app: what the checkout put in the metadata, or `default`.
fn subscription_type(object: &Value) -> String {
    text(&object["metadata"]["type"])
        .or_else(|| text(&object["metadata"]["name"]))
        .unwrap_or_else(|| "default".to_owned())
}

pub(super) fn items(object: &Value) -> laravel::Result<&Vec<Value>> {
    object["items"]["data"]
        .as_array()
        .filter(|items| !items.is_empty())
        .ok_or_else(|| laravel::Error::msg("The Stripe subscription has no items."))
}

fn quantity(item: &Value) -> Option<i32> {
    item["quantity"].as_i64().and_then(|quantity| quantity.try_into().ok())
}

pub(super) fn required<'a>(object: &'a Value, field: &str) -> laravel::Result<&'a str> {
    object[field]
        .as_str()
        .ok_or_else(|| laravel::Error::msg(format!("The Stripe object has no `{field}`.")))
}

fn text(value: &Value) -> Option<String> {
    value.as_str().map(str::to_owned)
}

/// A Unix time of Stripe's, none when there is none.
pub fn timestamp(value: &Value) -> Option<Timestamp> {
    value.as_i64().and_then(|seconds| Timestamp::from_second(seconds).ok())
}
