use laravel::prelude::*;
use serde::{Deserialize, Serialize};

/// Where a transaction came from. Stored in `transactions.source`.
// @parity enum:App\Enums\TransactionSource
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
pub enum TransactionSource {
    #[serde(rename = "manually_created")]
    ManuallyCreated,
    #[default]
    #[serde(rename = "imported")]
    Imported,
    #[serde(rename = "enablebanking")]
    EnableBanking,
    #[serde(rename = "wise")]
    Wise,
}

impl TransactionSource {
    pub const ALL: [Self; 4] = [Self::ManuallyCreated, Self::Imported, Self::EnableBanking, Self::Wise];
}

/// Who made a label and manages it. Stored in `labels.source`.
// @parity enum:App\Enums\LabelSource
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
pub enum LabelSource {
    #[default]
    #[serde(rename = "user")]
    User,
    #[serde(rename = "saving_goal")]
    SavingsGoal,
    /// The "Estimate" label on the rough monthly expenses typed in during onboarding.
    #[serde(rename = "estimate")]
    Estimate,
}

/// Which figures a saved filter's analysis shows. Stored in `saved_filters.analysis_mode`.
// @parity enum:App\Enums\AnalysisMode
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum AnalysisMode {
    Expense,
    Income,
    Trend,
}
