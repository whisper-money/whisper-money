//! The seeded accounts' data: the public demo, the app-store reviewer and the press account, each
//! described in one shape (`ResetDemoAccountCommand`'s `DEMO_ACCOUNTS` and `DEMO_BUDGETS`,
//! `DemoLabelsProvider`, `DemoAutomationRulesProvider` and `PressDataset`). Add an account by adding
//! a dataset, never by copying the seeder.
//!
//! Category names are canonical English: the seeder resolves them to the account's locale.

mod demo_templates;
mod press;
pub mod seeder;
#[cfg(test)]
mod tests;
pub mod transactions;

use serde::Serialize;
use serde_json::{Value, json};

use self::transactions::{Frequency, Template, template};
use crate::enums::{AccountType, BudgetPeriodType, CategoryType, PropertyType, RolloverType};

/// One account to seed, with the range its balance today is drawn from and how far a month's
/// balance may wander.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct SeedAccount {
    pub name: &'static str,
    #[serde(rename = "type")]
    pub account_type: AccountType,
    /// The shared bank it hangs off, by name; none for a flat or cash.
    pub bank: Option<&'static str>,
    pub balance_min: i64,
    pub balance_max: i64,
    pub monthly_variance: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub loan: Option<SeedLoan>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub real_estate: Option<SeedProperty>,
}

const fn account(
    name: &'static str,
    account_type: AccountType,
    bank: Option<&'static str>,
    balance: (i64, i64),
    monthly_variance: i64,
) -> SeedAccount {
    SeedAccount {
        name,
        account_type,
        bank,
        balance_min: balance.0,
        balance_max: balance.1,
        monthly_variance,
        loan: None,
        real_estate: None,
    }
}

/// The mortgage behind a loan account: its balances follow the amortization.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct SeedLoan {
    pub original_amount: i64,
    pub annual_interest_rate: f64,
    pub loan_term_months: i64,
    pub start_years_ago: i64,
}

/// The flat behind a real-estate account: its balances follow the revaluation.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct SeedProperty {
    pub property_type: PropertyType,
    pub address: &'static str,
    pub purchase_price: i64,
    pub purchase_years_ago: i64,
    pub area_value: i64,
    pub area_unit: &'static str,
    pub revaluation_percentage: f64,
}

/// A label, and the share of transactions (in percent) it lands on.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct SeedLabel {
    pub name: &'static str,
    pub color: &'static str,
    pub assignment_percentage: i64,
}

const fn label(name: &'static str, color: &'static str, assignment_percentage: i64) -> SeedLabel {
    SeedLabel {
        name,
        color,
        assignment_percentage,
    }
}

/// An automation rule, with the category its action sets.
#[derive(Clone, Debug, Serialize)]
pub struct SeedRule {
    pub title: &'static str,
    pub priority: i64,
    pub rules_json: Value,
    pub category_name: Option<&'static str>,
    pub action_note: Option<&'static str>,
}

/// A budget over one category.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct SeedBudget {
    pub name: &'static str,
    pub category_name: &'static str,
    pub period_type: BudgetPeriodType,
    pub period_start_day: i64,
    pub rollover_type: RolloverType,
    pub allocated_amount: i64,
}

/// A category the defaults lack.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct ExtraCategory {
    pub name: &'static str,
    pub icon: &'static str,
    pub color: &'static str,
    #[serde(rename = "type")]
    pub category_type: CategoryType,
}

/// Everything one seeded account is made of.
#[derive(Clone, Debug, Serialize)]
pub struct Dataset {
    pub name: &'static str,
    /// The locale the account is switched to; none keeps the user's.
    pub locale: Option<&'static str>,
    pub currency: &'static str,
    /// What its fake subscription's `stripe_id` starts with, which keeps it out of the metrics.
    pub subscription_prefix: &'static str,
    pub accounts: Vec<SeedAccount>,
    pub labels: Vec<SeedLabel>,
    pub rules: Vec<SeedRule>,
    pub budgets: Vec<SeedBudget>,
    pub extra_categories: Vec<ExtraCategory>,
    pub transaction_templates: Vec<Template>,
}

/// `DEMO_ACCOUNTS`.
const DEMO_ACCOUNTS: [SeedAccount; 6] = [
    account(
        "Primary Checking",
        AccountType::Checking,
        Some("BBVA"),
        (2_000_000, 3_500_000),
        150_000,
    ),
    account(
        "Joint Checking",
        AccountType::Checking,
        Some("BBVA"),
        (500_000, 1_200_000),
        80_000,
    ),
    account(
        "Emergency Fund",
        AccountType::Savings,
        Some("ING Direct"),
        (1_200_000, 1_800_000),
        25_000,
    ),
    account(
        "401(k) Retirement",
        AccountType::Retirement,
        Some("Indexa Capital"),
        (8_500_000, 12_500_000),
        350_000,
    ),
    account(
        "Brokerage Account",
        AccountType::Investment,
        Some("Indexa Capital"),
        (1_500_000, 3_500_000),
        200_000,
    ),
    account(
        "Cryptos",
        AccountType::Investment,
        Some("Binance"),
        (1_500_000, 4_500_000),
        100_000,
    ),
];

/// `DEMO_BUDGETS`.
const DEMO_BUDGETS: [SeedBudget; 2] = [
    SeedBudget {
        name: "Monthly Groceries",
        category_name: "Groceries",
        period_type: BudgetPeriodType::Monthly,
        period_start_day: 1,
        rollover_type: RolloverType::CarryOver,
        allocated_amount: 320_000,
    },
    SeedBudget {
        name: "Weekly Dining Out",
        category_name: "Cafes, restaurants, bars",
        period_type: BudgetPeriodType::Weekly,
        period_start_day: 0,
        rollover_type: RolloverType::Reset,
        allocated_amount: 20_000,
    },
];

/// `DemoLabelsProvider::getLabels()`.
const DEMO_LABELS: [SeedLabel; 3] = [
    label("Essential", "green", 40),
    label("Recurring", "blue", 25),
    label("Review Later", "amber", 15),
];

/// `{"in": [needle, {"var": "description"}]}`: the description contains `needle`.
fn description_has(needle: &str) -> Value {
    json!({ "in": [needle, { "var": "description" }] })
}

/// Any of the descriptions.
fn description_has_any(needles: &[&str]) -> Value {
    json!({ "or": needles.iter().map(|needle| description_has(needle)).collect::<Vec<_>>() })
}

/// An income whose description contains `needle`.
fn income_described_as(needle: &str) -> Value {
    json!({ "and": [{ ">": [{ "var": "amount" }, 0] }, description_has(needle)] })
}

const fn rule(title: &'static str, priority: i64, rules_json: Value, category_name: &'static str) -> SeedRule {
    SeedRule {
        title,
        priority,
        rules_json,
        category_name: Some(category_name),
        action_note: None,
    }
}

/// `DemoAutomationRulesProvider::getRules()`.
fn demo_rules() -> Vec<SeedRule> {
    vec![
        rule("Categorize Grocery Stores", 10, description_has("grocery"), "Groceries"),
        rule(
            "Categorize Coffee Shops",
            20,
            description_has_any(&["starbucks", "coffee"]),
            "Cafes, restaurants, bars",
        ),
        rule(
            "Categorize Gas Stations",
            30,
            description_has_any(&["gas", "fuel", "shell"]),
            "Fuel",
        ),
        rule("Categorize Salary Deposits", 5, income_described_as("salary"), "Salary"),
        rule(
            "Categorize Online Subscriptions",
            40,
            description_has_any(&["netflix", "spotify", "subscription"]),
            "Online services",
        ),
    ]
}

impl Dataset {
    /// `demoDataset()`: the public demo, in dollars, on the user's own locale.
    #[must_use]
    pub fn demo() -> Self {
        Self {
            name: "Demo User",
            locale: None,
            currency: "USD",
            subscription_prefix: "sub_demo_",
            accounts: DEMO_ACCOUNTS.to_vec(),
            labels: DEMO_LABELS.to_vec(),
            rules: demo_rules(),
            budgets: DEMO_BUDGETS.to_vec(),
            extra_categories: Vec::new(),
            transaction_templates: demo_templates::DEMO_TEMPLATES.to_vec(),
        }
    }

    /// `reviewDataset()`: the demo shaped to the test cases stored with the ChatGPT submission, in
    /// euros, pinned to English (a Spanish account would seed category names the English templates
    /// no longer resolve to), with a Cash account to log a cash expense on and a few Uber rides
    /// misfiled under Shopping for the reviewer to move.
    #[must_use]
    pub fn review() -> Self {
        let demo = Self::demo();
        let mut accounts = demo.accounts.clone();
        accounts.push(account("Cash", AccountType::Others, None, (15_000, 40_000), 5_000));
        let mut transaction_templates = demo.transaction_templates.clone();
        transaction_templates.push(template("Uber Ride", -3_500, -1_200, "Shopping", Frequency::Quarterly));

        Self {
            locale: Some("en"),
            currency: "EUR",
            accounts,
            extra_categories: vec![ExtraCategory {
                name: "Shopping",
                icon: "ShoppingBag",
                color: "pink",
                category_type: CategoryType::Expense,
            }],
            transaction_templates,
            ..demo
        }
    }

    /// `PressDataset::get()`: the press account's plausible Spanish financial life.
    #[must_use]
    pub fn press() -> Self {
        press::dataset()
    }
}
