use serde::{Deserialize, Serialize};

/// What a plan unlocks, as the gates ask for it.
// @parity enum:App\Enums\PlanFeature
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanFeature {
    /// Banks reached through the open-banking aggregator (Enable Banking).
    BankAggregator,
    /// Providers we integrate with directly: brokers, exchanges and Wise.
    DirectIntegrations,
    AiSuggestions,
    McpAccess,
    ApiAccess,
}

impl PlanFeature {
    /// Whether the feature is gated behind a paid (Standard) plan.
    #[must_use]
    pub const fn requires_pro_plan(self) -> bool {
        match self {
            Self::BankAggregator
            | Self::DirectIntegrations
            | Self::AiSuggestions
            | Self::McpAccess
            | Self::ApiAccess => true,
        }
    }
}
