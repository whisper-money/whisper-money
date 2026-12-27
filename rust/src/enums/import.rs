use laravel::prelude::*;
use serde::{Deserialize, Serialize};

/// The app a full import came from: it decides which column layout the wizard pre-fills.
// @parity enum:App\Enums\ImportSource
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum ImportSource {
    Banktrack,
    MoneyPro,
    Generic,
}

impl ImportSource {
    pub const ALL: [Self; 3] = [Self::Banktrack, Self::MoneyPro, Self::Generic];

    /// What a name the import can't take as it is gets in brackets: "Empresa (Banktrack)".
    #[must_use]
    pub const fn name_suffix(self) -> &'static str {
        match self {
            Self::Banktrack => "Banktrack",
            Self::MoneyPro => "Money Pro",
            Self::Generic => "import",
        }
    }

    #[must_use]
    pub const fn value(self) -> &'static str {
        match self {
            Self::Banktrack => "banktrack",
            Self::MoneyPro => "money_pro",
            Self::Generic => "generic",
        }
    }
}

/// What a full import does with what the space already holds: add to it, or wipe the manual
/// accounts first.
// @parity enum:App\Enums\ImportMode
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum ImportMode {
    Add,
    Wipe,
}

/// Where a full import is: receiving its rows, waiting for a worker, running, finished, or being
/// undone.
// @parity enum:App\Enums\ImportStatus
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum ImportStatus {
    Draft,
    Queued,
    Processing,
    Completed,
    Failed,
    Undoing,
}

impl ImportStatus {
    pub const RUNNING: [Self; 2] = [Self::Queued, Self::Processing];

    /// Whether the import got as far as writing anything it could leave behind.
    #[must_use]
    pub const fn is_finished(self) -> bool {
        matches!(self, Self::Completed | Self::Failed)
    }
}

/// The stage a full import has reached, as the progress screen shows it.
// @parity enum:App\Enums\ImportStage
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportStage {
    Upload,
    Queued,
    Wipe,
    Accounts,
    Categories,
    Transactions,
    Balances,
    Ai,
    Done,
}

/// The rows a staged chunk of a full import carries.
// @parity enum:App\Enums\ImportChunkKind
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum ImportChunkKind {
    Transactions,
    Balances,
}

impl ImportChunkKind {
    pub const ALL: [Self; 2] = [Self::Transactions, Self::Balances];

    #[must_use]
    pub const fn value(self) -> &'static str {
        match self {
            Self::Transactions => "transactions",
            Self::Balances => "balances",
        }
    }
}

/// What a full import does with one account found in the file.
// @parity enum:App\Enums\ImportAccountAction
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum ImportAccountAction {
    Create,
    Map,
    Merge,
    Skip,
}

/// What a full import does with one category found in the file: reuse one, or create it.
// @parity enum:App\Enums\ImportCategoryAction
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum ImportCategoryAction {
    Match,
    Create,
}

/// What happens to the movements a full import left uncategorized.
// @parity enum:App\Enums\ImportAiStatus
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportAiStatus {
    Skipped,
    Onboarding,
    Unavailable,
    Queued,
    Running,
    Done,
    Failed,
}
