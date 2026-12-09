use laravel::prelude::*;
use serde::{Deserialize, Serialize};

/// What an account holds, stored in `accounts.type`.
// @parity enum:App\Enums\AccountType
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum AccountType {
    Checking,
    CreditCard,
    Investment,
    Loan,
    Retirement,
    RealEstate,
    Savings,
    Others,
}

impl AccountType {
    pub const ALL: [Self; 8] = [
        Self::Checking,
        Self::CreditCard,
        Self::Investment,
        Self::Loan,
        Self::Retirement,
        Self::RealEstate,
        Self::Savings,
        Self::Others,
    ];

    /// Why a balance written for an account without one is refused.
    pub const NO_BALANCE_MESSAGE: &str = "A credit card has no balance: it has a credit limit instead.";

    /// The value the column and the frontend hold, such as `credit_card`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Checking => "checking",
            Self::CreditCard => "credit_card",
            Self::Investment => "investment",
            Self::Loan => "loan",
            Self::Retirement => "retirement",
            Self::RealEstate => "real_estate",
            Self::Savings => "savings",
            Self::Others => "others",
        }
    }

    /// Whether the account tracks an invested amount, and so gains and losses.
    #[must_use]
    pub const fn supports_invested_amount(self) -> bool {
        matches!(self, Self::Investment | Self::Retirement | Self::Savings)
    }

    /// Whether money booked on it has been set aside rather than spent.
    #[must_use]
    pub const fn is_set_aside(self) -> bool {
        matches!(self, Self::Savings | Self::Investment | Self::Retirement)
    }

    #[must_use]
    pub const fn reduces_net_worth(self) -> bool {
        matches!(self, Self::Loan)
    }

    /// Credit cards are spending accounts, not wealth: the net worth neither adds nor subtracts them.
    #[must_use]
    pub const fn counts_in_net_worth(self) -> bool {
        !matches!(self, Self::CreditCard)
    }

    /// A credit card has a limit and what is in use of it instead of a balance.
    #[must_use]
    pub const fn has_balance(self) -> bool {
        !matches!(self, Self::CreditCard)
    }

    /// Balance tracking only, the narrower concept the net-worth charts use: a loan is not one.
    #[must_use]
    pub const fn is_non_transactional(self) -> bool {
        matches!(self, Self::Investment | Self::Retirement | Self::RealEstate)
    }

    /// Whether the account page lists transactions for it (the frontend's `isTransactionalAccount`).
    #[must_use]
    pub const fn has_transaction_ledger(self) -> bool {
        !matches!(
            self,
            Self::Investment | Self::Loan | Self::Retirement | Self::RealEstate
        )
    }

    /// Every type with a transaction ledger, for the queries that name them.
    #[must_use]
    pub fn with_transaction_ledger() -> Vec<Self> {
        Self::ALL
            .into_iter()
            .filter(|kind| kind.has_transaction_ledger())
            .collect()
    }

    /// Whether a bank connection can sync transactions into it.
    #[must_use]
    pub const fn can_sync_bank_transactions(self) -> bool {
        matches!(self, Self::Checking | Self::CreditCard | Self::Savings | Self::Others)
    }
}
