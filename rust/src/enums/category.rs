use laravel::prelude::*;
use serde::{Deserialize, Serialize};

/// What a category books: earnings, spending, or money moved between accounts or set aside.
/// Stored in `categories.type`.
// @parity enum:App\Enums\CategoryType
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum CategoryType {
    Income,
    Expense,
    Transfer,
    Savings,
    Investment,
}

impl CategoryType {
    pub const ALL: [Self; 5] = [
        Self::Income,
        Self::Expense,
        Self::Transfer,
        Self::Savings,
        Self::Investment,
    ];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Income => "Income",
            Self::Expense => "Expense",
            Self::Transfer => "Transfer",
            Self::Savings => "Savings",
            Self::Investment => "Investment",
        }
    }

    /// Whether this category sets money aside rather than spending or earning it.
    #[must_use]
    pub const fn is_set_aside(self) -> bool {
        matches!(self, Self::Savings | Self::Investment)
    }

    /// The cashflow direction a root category of this type starts with: money set aside leaves
    /// the cashflow, everything else stays out of it.
    #[must_use]
    pub const fn default_cashflow_direction(self) -> CategoryCashflowDirection {
        if self.is_set_aside() {
            CategoryCashflowDirection::Outflow
        } else {
            CategoryCashflowDirection::Hidden
        }
    }
}

/// How the cashflow page shows a category's movements. Stored in `categories.cashflow_direction`.
// @parity enum:App\Enums\CategoryCashflowDirection
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum CategoryCashflowDirection {
    #[default]
    Hidden,
    Inflow,
    Outflow,
}

impl CategoryCashflowDirection {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Hidden => "Do not show",
            Self::Inflow => "Show as cash inflow",
            Self::Outflow => "Show as cash outflow",
        }
    }
}

/// What happens to a category's children when it is deleted: lifted to its own parent, made
/// roots, or deleted with it.
// @parity enum:App\Enums\CategoryDeletionStrategy
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum CategoryDeletionStrategy {
    #[default]
    Reparent,
    Promote,
    Cascade,
}

/// The colors a category or a label may take: `CategoryColor` and `LabelColor`, which list the
/// same values.
// @parity enum:App\Enums\CategoryColor
// @parity enum:App\Enums\LabelColor
pub const PALETTE: [&str; 20] = [
    "amber", "blue", "cyan", "emerald", "fuchsia", "gray", "green", "indigo", "lime", "neutral", "orange", "pink",
    "purple", "red", "rose", "slate", "stone", "teal", "violet", "yellow",
];

/// Who put a transaction in its category. Stored in `transactions.category_source` and
/// `category_corrections.source`.
// @parity enum:App\Enums\CategorySource
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum CategorySource {
    Manual,
    Rule,
    Ai,
    Bank,
}

impl CategorySource {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Manual => "Manual",
            Self::Rule => "Rule",
            Self::Ai => "AI",
            Self::Bank => "Bank",
        }
    }

    #[must_use]
    pub const fn is_ai(self) -> bool {
        matches!(self, Self::Ai)
    }
}
