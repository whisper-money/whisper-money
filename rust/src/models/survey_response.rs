//! The answers to the two exit surveys: why a subscriber cancels, why a user picks the free plan.

use laravel::model::{BelongsTo, Faker, IntoCreate, create, factory, model, update};
use laravel::str::Uuid;
use laravel::time::Timestamp;

use crate::enums::{CancellationOffer, CancellationOutcome, CancellationReason, FreePlanSurveyReason, PaywallGate};
use crate::models::concerns::SoftDeletes;
use crate::models::{User, model_date};

/// A row of `cancellation_survey_responses`: a subscriber's way through the cancellation flow,
/// pending until they cancel or take an offer.
#[model]
pub struct CancellationSurveyResponse {
    pub id: Uuid,
    pub user_id: Uuid,
    pub stripe_subscription_id: String,
    pub reason: CancellationReason,
    pub details: Option<String>,
    pub offer_shown: Option<CancellationOffer>,
    pub offer_accepted: Option<CancellationOffer>,
    pub outcome: Option<CancellationOutcome>,
    pub on_trial: bool,
    #[serde(serialize_with = "model_date::serialize")]
    pub created_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub updated_at: Option<Timestamp>,

    #[belongs_to(filter = User::not_deleted())]
    pub user: BelongsTo<User>,
}

impl CancellationSurveyResponse {
    #[must_use]
    pub const fn is_pending(&self) -> bool {
        self.outcome.is_none()
    }

    /// The subscriber took `offer` and stays.
    ///
    /// # Errors
    ///
    /// Fails when the row can't be updated.
    pub async fn mark_saved(&mut self, offer: CancellationOffer) -> laravel::Result<()> {
        update!(self {
            offer_accepted: Some(offer),
            outcome: Some(CancellationOutcome::Saved)
        })
        .await?;

        Ok(())
    }

    /// The subscriber canceled.
    ///
    /// # Errors
    ///
    /// Fails when the row can't be updated.
    pub async fn mark_canceled(&mut self) -> laravel::Result<()> {
        update!(self {
            outcome: Some(CancellationOutcome::Canceled)
        })
        .await?;

        Ok(())
    }
}

/// A row of `free_plan_survey_responses`: why a user chose the free plan at a paywall, and when
/// they converted afterwards, if they did.
#[model]
pub struct FreePlanSurveyResponse {
    pub id: Uuid,
    pub user_id: Uuid,
    pub reason: FreePlanSurveyReason,
    pub details: Option<String>,
    pub gate: PaywallGate,
    #[serde(serialize_with = "model_date::serialize")]
    pub converted_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub created_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub updated_at: Option<Timestamp>,

    #[belongs_to(filter = User::not_deleted())]
    pub user: BelongsTo<User>,
}

/// `Database\Factories\CancellationSurveyResponseFactory`: a pending response with a random reason.
#[factory(CancellationSurveyResponse)]
pub struct CancellationSurveyResponseFactory;

impl CancellationSurveyResponseFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<CancellationSurveyResponse> {
        let reason = *fake.pick(&CancellationReason::ALL);

        create!(CancellationSurveyResponse {
            user: User::factory(),
            stripe_subscription_id: format!("sub_{}", fake.alphanumeric(10)),
            reason,
            on_trial: false,
        })
    }

    #[must_use]
    pub fn canceled(self) -> Self {
        self.state(|response, _| response.outcome(CancellationOutcome::Canceled))
    }
}

/// `Database\Factories\FreePlanSurveyResponseFactory`: a random reason at a random paywall.
#[factory(FreePlanSurveyResponse)]
pub struct FreePlanSurveyResponseFactory;

impl FreePlanSurveyResponseFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<FreePlanSurveyResponse> {
        let reason = *fake.pick(&FreePlanSurveyReason::ALL);
        let gate = *fake.pick(&PaywallGate::ALL);

        create!(FreePlanSurveyResponse {
            user: User::factory(),
            reason,
            gate
        })
    }
}
