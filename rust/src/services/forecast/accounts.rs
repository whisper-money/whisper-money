//! The account types of `App\Services\Forecast\ForecastAccounts`: which accounts the forecast
//! covers by default, which hold the day-to-day money, and which are projected only.

use crate::enums::AccountType;

/// Left out unless the user includes them: what the checking account pays them each month is
/// already money leaving it.
const EXCLUDED_BY_DEFAULT: [AccountType; 3] = [AccountType::CreditCard, AccountType::Loan, AccountType::RealEstate];

/// Where the day-to-day money is: what the forecast warns about and what a transfer comes from.
const LIQUID: [AccountType; 2] = [AccountType::Checking, AccountType::Savings];

/// Projected for the day-to-day money: the liquid accounts and the credit card spent from.
const SPENDING: [AccountType; 3] = [AccountType::Checking, AccountType::Savings, AccountType::CreditCard];

#[must_use]
pub fn is_included_by_default(account_type: AccountType) -> bool {
    !EXCLUDED_BY_DEFAULT.contains(&account_type)
}

#[must_use]
pub fn is_liquid(account_type: AccountType) -> bool {
    LIQUID.contains(&account_type)
}

#[must_use]
pub fn is_projection_only(account_type: AccountType) -> bool {
    !SPENDING.contains(&account_type)
}
