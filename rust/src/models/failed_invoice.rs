use laravel::db::Condition;
use laravel::model::{BelongsTo, Faker, IntoCreate, create, factory, model};
use laravel::str::Uuid;
use laravel::time::{Dates, Timestamp, ToSpan};

use crate::models::concerns::SoftDeletes;
use crate::models::{Subscription, User, model_date};
use crate::services::stripe_payment::{billing_payment_url, payment_page_url};

/// A row of `failed_invoices`: a subscription invoice Stripe could not collect, as the dunning
/// emails and the in-app payment banner need it, kept in step from Stripe's webhooks.
#[model]
pub struct FailedInvoice {
    pub id: Uuid,
    pub user_id: Uuid,
    pub stripe_invoice_id: String,
    pub stripe_subscription_id: String,
    pub amount_due: u32,
    pub currency: String,
    pub billing_interval: Option<String>,
    #[default]
    pub is_first_charge_after_trial: bool,
    #[default]
    pub attempt_count: u16,
    pub payment_intent_id: Option<String>,
    #[serde(serialize_with = "model_date::serialize_required")]
    pub first_failed_at: Timestamp,
    #[serde(serialize_with = "model_date::serialize")]
    pub next_payment_attempt_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub action_required_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub resolved_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub created_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub updated_at: Option<Timestamp>,

    #[belongs_to(filter = User::not_deleted())]
    pub user: BelongsTo<User>,
    /// The local copy of the subscription the invoice bills.
    #[belongs_to(foreign_key = "stripe_subscription_id", owner_key = "stripe_id")]
    pub subscription: BelongsTo<Subscription>,
}

impl FailedInvoice {
    /// Invoices Stripe is still trying to collect: `scopeOpen`.
    #[must_use]
    pub fn open() -> Condition {
        Self::resolved_at.is_null()
    }

    #[must_use]
    pub const fn is_open(&self) -> bool {
        self.resolved_at.is_none()
    }

    /// Invoices the bank holds for a 3D Secure confirmation, with a payment intent to confirm:
    /// `scopeAwaitingConfirmation`.
    #[must_use]
    pub fn awaiting_confirmation() -> Condition {
        Self::action_required_at.is_not_null() & Self::payment_intent_id.is_not_null()
    }

    /// The page where the user confirms the payment with their bank, which sends them back to the
    /// billing settings, with `return_query` (such as UTM parameters) on their address:
    /// `confirmationUrl()`. None without a payment to confirm.
    #[must_use]
    pub fn confirmation_url(&self, return_query: Option<&str>) -> Option<String> {
        let id = self.payment_intent_id.as_deref()?;

        Some(match return_query {
            Some(query) => payment_page_url(id, &format!("{}?{query}", laravel::url::to("/settings/billing"))),
            None => billing_payment_url(id),
        })
    }
}

/// `Database\Factories\FailedInvoiceFactory`: a first failed monthly charge of 5.99 €.
#[factory(FailedInvoice)]
pub struct FailedInvoiceFactory;

impl FailedInvoiceFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<FailedInvoice> {
        let now = laravel::now();

        create!(FailedInvoice {
            user: User::factory(),
            stripe_invoice_id: format!("in_{}", fake.unique().alphanumeric(10)),
            stripe_subscription_id: format!("sub_{}", fake.alphanumeric(10)),
            amount_due: 599_u32,
            currency: "eur",
            billing_interval: "month",
            is_first_charge_after_trial: false,
            attempt_count: 1_u16,
            first_failed_at: now.timestamp(),
            next_payment_attempt_at: now.plus(2.days()).timestamp(),
        })
    }

    #[must_use]
    pub fn awaiting_confirmation(self, payment_intent_id: &str) -> Self {
        let payment_intent_id = payment_intent_id.to_owned();
        self.state(move |invoice, _| {
            invoice
                .payment_intent_id(&payment_intent_id)
                .action_required_at(laravel::now().timestamp())
        })
    }

    #[must_use]
    pub fn resolved(self) -> Self {
        self.state(|invoice, _| invoice.resolved_at(laravel::now().timestamp()))
    }
}
