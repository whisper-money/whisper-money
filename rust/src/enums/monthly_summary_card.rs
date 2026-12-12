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

    /// The value the PHP enum stores and the card routes carry.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Streak => "streak",
            Self::SavingsRate => "savings_rate",
            Self::SavingsGoal => "savings_goal",
            Self::NetWorth => "net_worth",
            Self::SpendingSplit => "spending_split",
        }
    }

    /// Whether the card can be drawn from a single month, with nothing to compare against.
    #[must_use]
    pub const fn works_without_history(self) -> bool {
        matches!(self, Self::SavingsRate | Self::SpendingSplit)
    }
}

#[cfg(test)]
mod tests {
    use super::MonthlySummaryCard;

    #[test]
    fn the_route_name_is_the_stored_value() {
        for card in MonthlySummaryCard::ALL {
            assert_eq!(serde_json::to_value(card).unwrap(), card.as_str());
        }
    }
}
