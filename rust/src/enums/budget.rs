use std::ops::RangeInclusive;

use laravel::prelude::*;
use serde::{Deserialize, Serialize};

/// Whether a budget covers spending that repeats at the same amount every period (rent,
/// subscriptions) or spending the user can adjust (groceries, restaurants). Cashflow splits
/// expenses by it. Stored in `budgets.expense_type`.
// @parity enum:App\Enums\BudgetExpenseType
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum BudgetExpenseType {
    Fixed,
    #[default]
    Variable,
}

/// A block of a cashflow period: the expenses fixed budgets track, the ones variable budgets track,
/// the ones no budget tracks, and what was saved or invested.
// @parity enum:App\Enums\CashflowBlock
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum CashflowBlock {
    Fixed,
    Variable,
    General,
    Saved,
    Invested,
}

/// The alerts a budget can send about its periods.
// @parity enum:App\Enums\BudgetNotificationType
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum BudgetNotificationType {
    NewTransaction,
    CloseToLimit,
    OverLimit,
}

impl BudgetNotificationType {
    /// The email's subject and heading, before translation, with a `:budget` placeholder.
    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::NewTransaction => "New transaction in \":budget\"",
            Self::CloseToLimit => "\":budget\" is close to its limit",
            Self::OverLimit => "\":budget\" is over its limit",
        }
    }
}

/// How long each period of a budget lasts. Stored in `budgets.period_type`.
// @parity enum:App\Enums\BudgetPeriodType
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum BudgetPeriodType {
    Monthly,
    Weekly,
    Biweekly,
    Yearly,
    Quarterly,
}

impl BudgetPeriodType {
    pub const ALL: [Self; 5] = [
        Self::Monthly,
        Self::Weekly,
        Self::Biweekly,
        Self::Yearly,
        Self::Quarterly,
    ];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Monthly => "Monthly",
            Self::Weekly => "Weekly",
            Self::Biweekly => "Bi-weekly",
            Self::Yearly => "Yearly",
            Self::Quarterly => "Quarterly",
        }
    }

    /// The values `period_start_day` accepts (PHP's `startDayRules`): a day of the week for the
    /// two week-based periods, where 0 is Sunday, and a day of the month otherwise. Yearly and
    /// quarterly windows ignore the column, so theirs is the harmless range.
    #[must_use]
    pub const fn start_day_range(self) -> RangeInclusive<i32> {
        match self {
            Self::Weekly | Self::Biweekly => 0..=6,
            Self::Monthly | Self::Yearly | Self::Quarterly => 1..=31,
        }
    }
}

/// What happens to what is left of a budget period when it ends. Stored in
/// `budgets.rollover_type`.
// @parity enum:App\Enums\RolloverType
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum RolloverType {
    #[default]
    CarryOver,
    Reset,
}

impl RolloverType {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::CarryOver => "Carry Over",
            Self::Reset => "Reset/Pool",
        }
    }

    #[must_use]
    pub const fn description(self) -> &'static str {
        match self {
            Self::CarryOver => "Remaining balance carries over to next period",
            Self::Reset => "Remaining balance returns to available money pool",
        }
    }
}
