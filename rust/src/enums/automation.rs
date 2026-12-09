use laravel::prelude::*;
use serde::{Deserialize, Serialize};

/// Who made an automation rule. Stored in `automation_rules.origin`.
// @parity enum:App\Enums\RuleOrigin
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum RuleOrigin {
    #[default]
    User,
    Ai,
    Correction,
}

impl RuleOrigin {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::User => "User",
            Self::Ai => "AI",
            Self::Correction => "Correction",
        }
    }

    #[must_use]
    pub const fn is_ai(self) -> bool {
        matches!(self, Self::Ai)
    }
}

/// What the user did with a rule suggestion. Stored in `rule_suggestions.status`.
// @parity enum:App\Enums\RuleSuggestionStatus
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum RuleSuggestionStatus {
    #[default]
    Pending,
    Accepted,
    Dismissed,
}

/// How far a rule suggestion run got. Stored in `suggestion_runs.status`.
// @parity enum:App\Enums\SuggestionRunStatus
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum SuggestionRunStatus {
    #[default]
    Pending,
    Processing,
    Completed,
    Empty,
    Failed,
}

impl SuggestionRunStatus {
    /// Whether the run produced usable suggestions and counts against the monthly throttle.
    #[must_use]
    pub const fn counts_toward_throttle(self) -> bool {
        matches!(self, Self::Completed)
    }

    #[must_use]
    pub const fn is_finished(self) -> bool {
        matches!(self, Self::Completed | Self::Empty | Self::Failed)
    }
}
