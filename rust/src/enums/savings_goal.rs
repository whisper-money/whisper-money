use laravel::prelude::*;
use serde::{Deserialize, Serialize};

/// Whether a savings goal saves towards a total or starts over every calendar month. Stored in
/// `savings_goals.kind`.
// @parity enum:App\Enums\SavingsGoalKind
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum SavingsGoalKind {
    #[default]
    OneOff,
    Monthly,
}

/// How a monthly savings goal sets its target: a fixed amount every month, or a share of the
/// income the user usually earns. Stored in `savings_goals.monthly_target_type` and
/// `savings_goal_periods.target_type`.
// @parity enum:App\Enums\MonthlyTargetType
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum MonthlyTargetType {
    Amount,
    IncomeRate,
}

/// How one month of a monthly savings goal went. A partial month (the goal was created in its
/// last days) and an archived one (the goal was archived during it) show what was saved but get
/// no verdict.
// @parity enum:App\Enums\SavingsGoalMonthStatus
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum SavingsGoalMonthStatus {
    Met,
    Missed,
    InProgress,
    Partial,
    Archived,
}

impl SavingsGoalMonthStatus {
    /// Whether the month counts towards months met, the streak and the totals.
    #[must_use]
    pub const fn is_judged(self) -> bool {
        matches!(self, Self::Met | Self::Missed)
    }
}
