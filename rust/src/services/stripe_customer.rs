//! The user as Stripe's customer.

use laravel::model::update;
use serde_json::Value;

use crate::models::User;
use crate::services::stripe::Stripe;
use crate::services::stripe_subscription::filled;
use crate::support::strings::trim;

/// The user Stripe knows as `customer`, one who deleted their account included.
///
/// # Errors
///
/// Fails when the user can't be read.
pub async fn billable(customer: &Value) -> laravel::Result<Option<User>> {
    let Some(customer) = filled(customer) else {
        return Ok(None);
    };

    User::query().filter(User::stripe_id.eq(customer)).first().await
}

/// The user's id in Stripe, which is told about them first if it doesn't know them. One it already
/// knows is asked for there.
///
/// # Errors
///
/// As [`create_customer`].
pub async fn customer_id(user: &mut User) -> laravel::Result<String> {
    if let Some(id) = &user.stripe_id {
        let customer = Stripe::new().customer(id, &[]).await?;

        return id_of(&customer);
    }

    create_customer(user).await
}

/// Tells Stripe about a user it doesn't know, and returns their id there.
///
/// # Errors
///
/// Fails with a [`StripeError`](crate::services::stripe::StripeError) when Stripe can't be asked or refuses, and when the user can't be
/// written.
pub async fn create_customer(user: &mut User) -> laravel::Result<String> {
    let details = [("name", user.name.as_str()), ("email", user.email.as_str())];
    let known: Vec<(&str, &str)> = details
        .into_iter()
        .filter(|(_, value)| !matches!(*value, "" | "0"))
        .collect();
    let customer = Stripe::new().post("/v1/customers", &known).await?;
    let id = id_of(&customer)?;
    update!(user {
        stripe_id: Some(id.clone())
    })
    .await?;

    Ok(id)
}

/// Who a customer is, for the team to read: `Jane Doe (jane@example.com)`, whichever of the two Stripe
/// has, or their id when it has neither or can't be asked.
pub async fn label(customer_id: Option<&str>) -> String {
    let Some(customer_id) = customer_id.filter(|id| !trim(id).is_empty()) else {
        return "unknown".to_owned();
    };
    let Ok(customer) = Stripe::new().customer(customer_id, &[]).await else {
        return customer_id.to_owned();
    };

    match ["name", "email"].map(|field| trim(customer[field].as_str().unwrap_or_default())) {
        ["", ""] => customer_id.to_owned(),
        [name, ""] => name.to_owned(),
        ["", email] => email.to_owned(),
        [name, email] => format!("{name} ({email})"),
    }
}

fn id_of(customer: &Value) -> laravel::Result<String> {
    customer["id"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| laravel::Error::msg("Stripe answered with a customer without an id"))
}
