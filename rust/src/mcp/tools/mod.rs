//! The tools the server offers.

mod accounts;
mod analytics;
mod automation_rules;
mod budgets;
mod categories;
mod dashboards;
mod forecast;
mod labels;
mod listings;
mod planning;
mod savings_goals;
mod transaction_writes;
mod transactions;
mod widgets;

use super::tool::Tool;

/// In the order `WhisperMoneyServer` lists them.
pub const ALL: [&Tool; 52] = [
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
    &dashboards::DASHBOARDS,
    &widgets::WIDGET_SDK,
    &widgets::WIDGET,
    &widgets::RENDER_WIDGET,
    &accounts::CREATE_ACCOUNT,
    &accounts::UPDATE_ACCOUNT,
    &transaction_writes::CREATE_TRANSACTION,
    &transaction_writes::UPDATE_TRANSACTION,
    &transaction_writes::DELETE_TRANSACTION,
    &transaction_writes::SPLIT_TRANSACTION,
    &transaction_writes::MERGE_TRANSACTION_SPLITS,
    &transaction_writes::CATEGORIZE_TRANSACTION,
    &transaction_writes::LABEL_TRANSACTION,
    &accounts::CREATE_BALANCE,
    &categories::CREATE_CATEGORY,
    &categories::UPDATE_CATEGORY,
    &categories::DELETE_CATEGORY,
    &labels::CREATE_LABEL,
    &labels::UPDATE_LABEL,
    &labels::DELETE_LABEL,
    &automation_rules::CREATE_AUTOMATION_RULE,
    &automation_rules::UPDATE_AUTOMATION_RULE,
    &automation_rules::DELETE_AUTOMATION_RULE,
    &automation_rules::APPLY_AUTOMATION_RULE,
    &budgets::CREATE_BUDGET,
    &budgets::UPDATE_BUDGET,
    &budgets::DELETE_BUDGET,
    &savings_goals::CREATE_SAVINGS_GOAL,
    &savings_goals::UPDATE_SAVINGS_GOAL,
    &dashboards::CREATE_DASHBOARD,
    &widgets::CREATE_WIDGET,
    &widgets::UPDATE_WIDGET,
    &dashboards::PLACE_WIDGET,
    &dashboards::REMOVE_WIDGET,
    &widgets::SET_WIDGET_STATE,
];
