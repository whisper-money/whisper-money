use laravel::prelude::*;
use serde::{Deserialize, Serialize};

/// The shareable cards a monthly summary can produce. The order of [`Self::ALL`] is the order the
/// card picker tries them in: the first whose condition holds wins, and the spending split closes
/// the list because there is always one to draw.
// @parity enum:App\Enums\MonthlySummaryCard
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum MonthlySummaryCard {
    Streak,
    SavingsRate,
    SavingsGoal,
    NetWorth,
    SpendingSplit,
}

impl MonthlySummaryCard {
    pub const ALL: [Self; 5] = [
        Self::Streak,
        Self::SavingsRate,
        Self::SavingsGoal,
        Self::NetWorth,
        Self::SpendingSplit,
    ];

    /// Whether the card can be drawn from a single month, with nothing to compare against.
    #[must_use]
    pub const fn works_without_history(self) -> bool {
        matches!(self, Self::SavingsRate | Self::SpendingSplit)
    }
}
