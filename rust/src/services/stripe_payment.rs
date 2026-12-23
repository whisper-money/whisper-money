//! The address of Cashier's payment page, where the user finishes a payment their bank holds.

use crate::support::php_str::rawurlencode;

/// Cashier's page to finish the payment `id`, going to `redirect` afterwards: `route('cashier.payment')`.
#[must_use]
pub fn payment_page_url(id: &str, redirect: &str) -> String {
    laravel::url::to(&format!(
        "/stripe/payment/{}?redirect={}",
        rawurlencode(id),
        rawurlencode(redirect)
    ))
}

/// [`payment_page_url`], coming back to the billing settings.
#[must_use]
pub fn billing_payment_url(id: &str) -> String {
    payment_page_url(id, &laravel::url::to("/settings/billing"))
}
