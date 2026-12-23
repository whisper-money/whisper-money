//! The tools the server offers.

mod analytics;
mod forecast;
mod listings;
mod planning;
mod transactions;

use super::tool::Tool;

/// In the order `WhisperMoneyServer` lists them. The tools missing here are still PHP's alone.
pub const ALL: [&Tool; 17] = [
    &transactions::SEARCH,
    &analytics::SPENDING_BY_CATEGORY,
    &analytics::SPENDING_BY_LABEL,
    &transactions::AGGREGATE,
    &analytics::CASHFLOW,
    &analytics::NET_WORTH,
    &forecast::FORECAST,
    &analytics::CREDIT_CARD_USAGE,
    &analytics::MONTHLY_SAVINGS,
    &listings::ACCOUNTS,
    &listings::CATEGORIES,
    &listings::LABELS,
    &planning::BUDGETS,
    &planning::SAVINGS_GOALS,
    &listings::AUTOMATION_RULES,
    &listings::SPACES,
    &listings::ACHIEVEMENTS,
];
