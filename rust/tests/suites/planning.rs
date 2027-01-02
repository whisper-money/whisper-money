//! Forecast, budgets, savings goals and cashflow. See "Tests and checks" in README.md.

// A test may read the real clock and environment (rust/clippy.toml is about the app).
#![allow(clippy::disallowed_methods)]

#[path = "../support/mod.rs"]
mod support;

#[path = "../budget_commands.rs"]
mod budget_commands;
#[path = "../budget_notifications.rs"]
mod budget_notifications;
#[path = "../budget_pages.rs"]
mod budget_pages;
#[path = "../budget_periods.rs"]
mod budget_periods;
#[path = "../budget_service.rs"]
mod budget_service;
#[path = "../budget_transactions.rs"]
mod budget_transactions;
#[path = "../budgets.rs"]
mod budgets;
#[path = "../cashflow.rs"]
mod cashflow;
#[path = "../cashflow_spending.rs"]
mod cashflow_spending;
#[path = "../category_analysis.rs"]
mod category_analysis;
#[path = "../forecast.rs"]
mod forecast;
#[path = "../forecast_alert_mail.rs"]
mod forecast_alert_mail;
#[path = "../forecast_alert_snoozes.rs"]
mod forecast_alert_snoozes;
#[path = "../forecast_alerts.rs"]
mod forecast_alerts;
#[path = "../forecast_alerts_parity.rs"]
mod forecast_alerts_parity;
#[path = "../forecast_backtest.rs"]
mod forecast_backtest;
#[path = "../forecast_backtest_parity.rs"]
mod forecast_backtest_parity;
#[path = "../forecast_drift.rs"]
mod forecast_drift;
#[path = "../forecast_engine.rs"]
mod forecast_engine;
#[path = "../forecast_matcher.rs"]
mod forecast_matcher;
#[path = "../forecast_matching_flow.rs"]
mod forecast_matching_flow;
#[path = "../forecast_matching_parity.rs"]
mod forecast_matching_parity;
#[path = "../forecast_page.rs"]
mod forecast_page;
#[path = "../forecast_page_parity.rs"]
mod forecast_page_parity;
#[path = "../forecast_plan.rs"]
mod forecast_plan;
#[path = "../forecast_plan_parity.rs"]
mod forecast_plan_parity;
#[path = "../forecast_policies.rs"]
mod forecast_policies;
#[path = "../forecast_recurring_charges.rs"]
mod forecast_recurring_charges;
#[path = "../forecast_recurring_detector.rs"]
mod forecast_recurring_detector;
#[path = "../forecast_recurring_parity.rs"]
mod forecast_recurring_parity;
#[path = "../forecast_refresh.rs"]
mod forecast_refresh;
#[path = "../forecast_review.rs"]
mod forecast_review;
#[path = "../forecast_review_count.rs"]
mod forecast_review_count;
#[path = "../forecast_review_parity.rs"]
mod forecast_review_parity;
#[path = "../forecast_rows.rs"]
mod forecast_rows;
#[path = "../forecast_simulation_parity.rs"]
mod forecast_simulation_parity;
#[path = "../forecast_snapshots.rs"]
mod forecast_snapshots;
#[path = "../forecast_spike_answers.rs"]
mod forecast_spike_answers;
#[path = "../forecast_suggestion_count.rs"]
mod forecast_suggestion_count;
#[path = "../forecast_suggestions.rs"]
mod forecast_suggestions;
#[path = "../forecast_writers_parity.rs"]
mod forecast_writers_parity;
#[path = "../loan_amortization.rs"]
mod loan_amortization;
#[path = "../net_worth.rs"]
mod net_worth;
#[path = "../recurring_charge_candidates.rs"]
mod recurring_charge_candidates;
#[path = "../recurring_charges.rs"]
mod recurring_charges;
#[path = "../recurring_created_charges.rs"]
mod recurring_created_charges;
#[path = "../recurring_link_candidates.rs"]
mod recurring_link_candidates;
#[path = "../recurring_links.rs"]
mod recurring_links;
#[path = "../recurring_matcher.rs"]
mod recurring_matcher;
#[path = "../savings_goal_notifications.rs"]
mod savings_goal_notifications;
#[path = "../savings_goal_pages.rs"]
mod savings_goal_pages;
#[path = "../savings_goal_pages_parity.rs"]
mod savings_goal_pages_parity;
#[path = "../savings_goals.rs"]
mod savings_goals;
#[path = "../spike_detector.rs"]
mod spike_detector;
#[path = "../transaction_shares.rs"]
mod transaction_shares;
