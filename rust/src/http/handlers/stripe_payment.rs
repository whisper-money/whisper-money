//! Cashier's `PaymentController`: the page where a payment Stripe holds is finished, with the bank's
//! confirmation (3D Secure) or another card. The payment's id is the key to it, as in Stripe's own
//! emails, so it asks for no login.

use laravel::prelude::*;
use laravel::time::tz;
use laravel::view::{data, view};
use serde_json::{Map, Value};

use crate::actions::cashier_webhooks::billable;
use crate::config::cashier::Cashier;
use crate::services::stripe::Stripe;
use crate::services::stripe_checkout::payment_page_url;
use crate::support::figures;

#[laravel::query]
pub struct PaymentQuery {
    redirect: Option<String>,
    redirect_status: Option<String>,
    source_type: Option<String>,
}

// @parity route:GET /stripe/payment/{id}
pub async fn show(
    Params(id): Params<String>,
    Query(query): Query<PaymentQuery>,
    request: Request,
) -> laravel::Result<Response> {
    let redirect = query.redirect.as_deref().filter(|redirect| !redirect.is_empty());
    if let Some(redirect) = redirect {
        verify_redirect(&request, redirect)?;
    }

    let payment = match Stripe::new().payment_intent(&id, &["payment_method"]).await {
        Err(error) if error.is_invalid_request() => laravel::abort!(404, "Payment not found."),
        payment => payment?,
    };
    let customer = billable(&payment["customer"]).await?;
    let method = query
        .source_type
        .as_deref()
        .or(payment["payment_method"]["type"].as_str());
    let method = method.filter(|method| {
        payment["payment_method_types"]
            .as_array()
            .is_some_and(|types| types.iter().any(|allowed| allowed == *method))
    });
    let redirect = absolute(redirect.unwrap_or("/"));
    let cashier = Cashier::current().await?;

    Ok(view(
        "rust::cashier.payment",
        data! {
            stripe_key => cashier.key,
            amount => amount(&payment, &cashier.currency_locale)?,
            payment_intent => shown(&payment),
            payment_method => method,
            name => customer.as_ref().map_or("", |customer| &customer.name),
            email => customer.as_ref().map_or("", |customer| &customer.email),
            error_message => if query.redirect_status.as_deref() == Some("failed") {
                "Something went wrong when trying to confirm the payment. Please try again."
            } else {
                ""
            },
            return_url => payment_page_url(&id, &redirect),
            redirect => redirect,
            year => laravel::now().timestamp().to_zoned_datetime(tz::TimeZone::UTC).year(),
        },
    )
    .into_response()
    // The page holds the payment's secret and the customer's name: Symfony's default.
    .with_header("Cache-Control", "no-cache, private"))
}

/// `VerifyRedirectUrl`: the way back stays in the app. It is read as a browser reads it, so an
/// address PHP's `parse_url()` can't make out (`https:///evil.com`) is refused here.
fn verify_redirect(request: &Request, redirect: &str) -> laravel::Result<()> {
    let url = url::Url::parse(&request.origin())?.join(redirect).ok();
    if url
        .as_ref()
        .is_some_and(|url| !matches!(url.scheme(), "http" | "https"))
    {
        laravel::abort!(403, "Redirect scheme not allowed.");
    }
    if url.as_ref().and_then(url::Url::host_str) != Some(request.host().to_ascii_lowercase().as_str()) {
        laravel::abort!(403, "Redirect host mismatch.");
    }

    Ok(())
}

/// `url($path)`.
fn absolute(redirect: &str) -> String {
    if redirect.starts_with("http://") || redirect.starts_with("https://") {
        return redirect.to_owned();
    }

    let (path, query) = redirect.split_at(redirect.find('?').unwrap_or(redirect.len()));
    let url = laravel::url::to(&format!("/{}", path.trim_matches('/')));

    format!("{}{query}", url.trim_end_matches('/'))
}

/// `Payment::amount()`: `Cashier::formatAmount()`, whose space before the symbol is a wide one.
fn amount(payment: &Value, locale: &str) -> laravel::Result<String> {
    let (Some(amount), Some(currency)) = (payment["amount"].as_i64(), payment["currency"].as_str()) else {
        return Err(laravel::Error::msg("The Stripe payment has no amount."));
    };

    Ok(figures::money_in(amount, currency, locale, None).replace('\u{202F}', "\u{A0}"))
}

/// What the page's script is told of the payment, and nothing more.
fn shown(payment: &Value) -> Value {
    let mut shown: Map<String, Value> = ["id", "status", "client_secret", "payment_method_types"]
        .into_iter()
        .filter(|field| !payment[field].is_null())
        .map(|field| (field.to_owned(), payment[field].clone()))
        .collect();
    if let Some(id) = payment["payment_method"]["id"].as_str() {
        shown.insert("payment_method".to_owned(), serde_json::json!({ "id": id }));
    }

    Value::Object(shown)
}
