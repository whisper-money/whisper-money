//! The enums of the paywall, the cancellation flow and the free-plan survey.

use laravel::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Why a subscriber says they are canceling, stored in `cancellation_survey_responses.reason`.
// @parity enum:App\Enums\CancellationReason
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum CancellationReason {
    NotUsingEnough,
    JustTrying,
    MissingFeature,
    SwitchingApp,
    BankConnectionProblems,
    TooExpensive,
    TooComplex,
    DontTrustBank,
    Other,
}

impl CancellationReason {
    /// Every case, in the PHP enum's order.
    pub const ALL: [Self; 9] = [
        Self::NotUsingEnough,
        Self::JustTrying,
        Self::MissingFeature,
        Self::SwitchingApp,
        Self::BankConnectionProblems,
        Self::TooExpensive,
        Self::TooComplex,
        Self::DontTrustBank,
        Self::Other,
    ];

    /// The `cancellation_details.feedback` value Stripe accepts for the reason.
    #[must_use]
    pub const fn stripe_feedback(self) -> &'static str {
        match self {
            Self::NotUsingEnough => "unused",
            Self::MissingFeature | Self::BankConnectionProblems => "missing_features",
            Self::SwitchingApp => "switched_service",
            Self::TooExpensive => "too_expensive",
            Self::TooComplex => "too_complex",
            Self::JustTrying | Self::DontTrustBank | Self::Other => "other",
        }
    }
}

/// What the cancellation flow offers to keep a subscriber.
// @parity enum:App\Enums\CancellationOffer
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum CancellationOffer {
    RetentionCoupon,
    SwitchToYearly,
    Pause,
    ExtendTrial,
    Roadmap,
    Support,
}

/// How a cancellation flow ended: the subscriber left, or took an offer and stayed.
// @parity enum:App\Enums\CancellationOutcome
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum CancellationOutcome {
    Canceled,
    Saved,
}

/// Why a user picks the free plan, stored in `free_plan_survey_responses.reason`.
// @parity enum:App\Enums\FreePlanSurveyReason
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum FreePlanSurveyReason {
    TooExpensive,
    StillTrying,
    NoNeedForSyncOrAi,
    DontTrustBankConnection,
    UseTooLittle,
    Other,
}

impl FreePlanSurveyReason {
    /// Every case, in the PHP enum's order.
    pub const ALL: [Self; 6] = [
        Self::TooExpensive,
        Self::StillTrying,
        Self::NoNeedForSyncOrAi,
        Self::DontTrustBankConnection,
        Self::UseTooLittle,
        Self::Other,
    ];
}

/// Which paywall a user met.
// @parity enum:App\Enums\PaywallGate
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "kebab-case")]
pub enum PaywallGate {
    Soft,
    FormerSubscriber,
    Hard,
}

impl PaywallGate {
    /// Every case, in the PHP enum's order.
    pub const ALL: [Self; 3] = [Self::Soft, Self::FormerSubscriber, Self::Hard];
}

/// The upsell point a checkout started from, carried through Stripe as subscription metadata and
/// stored in `subscriptions.upsell_source`.
// @parity enum:App\Enums\UpsellSource
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum UpsellSource {
    AiCategorization,
    Connections,
    Accounts,
    OnboardingBank,
    OnboardingBroker,
    OnboardingAi,
    SecondOffer,
    Paywall,
    Billing,
    Api,
    Mcp,
    Forecast,
}

impl UpsellSource {
    /// Where a checkout started from this point sends the user back to, as the onboarding's query:
    /// the three gates interrupt a step, so they return to it with the picker reopened.
    #[must_use]
    pub fn onboarding_return(self) -> Option<Value> {
        match self {
            Self::OnboardingBank => Some(json!({ "step": "create-account", "connect": "bank" })),
            Self::OnboardingBroker => Some(json!({ "step": "create-account", "connect": "broker" })),
            Self::OnboardingAi => Some(json!({ "step": "ai-suggestions" })),
            _ => None,
        }
    }

    /// Whether the screen behind this point discloses what the AI sorting sends out, and so may
    /// switch the consent on with the plan.
    #[must_use]
    pub const fn grants_ai_consent(self) -> bool {
        matches!(
            self,
            Self::OnboardingBank
                | Self::OnboardingBroker
                | Self::OnboardingAi
                | Self::AiCategorization
                | Self::SecondOffer
        )
    }
}

#[cfg(test)]
mod tests {
    use super::UpsellSource;

    #[test]
    fn only_the_screens_that_disclose_it_switch_the_ai_consent_on() {
        for source in [
            UpsellSource::Paywall,
            UpsellSource::Billing,
            UpsellSource::Api,
            UpsellSource::Mcp,
            UpsellSource::Forecast,
        ] {
            assert!(
                source.onboarding_return().is_none() && !source.grants_ai_consent(),
                "{source:?}"
            );
        }
        for source in [UpsellSource::AiCategorization, UpsellSource::SecondOffer] {
            assert!(
                source.onboarding_return().is_none() && source.grants_ai_consent(),
                "{source:?}"
            );
        }
    }
}
