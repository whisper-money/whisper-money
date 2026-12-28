//! AI features, monthly summaries, achievements and automation rules. See "Tests and checks" in README.md.

// A test may read the real clock and environment (rust/clippy.toml is about the app).
#![allow(clippy::disallowed_methods)]

#[path = "../support/mod.rs"]
mod support;

#[path = "../achievement_card.rs"]
mod achievement_card;
#[path = "../achievement_engine.rs"]
mod achievement_engine;
#[path = "../achievement_sweep.rs"]
mod achievement_sweep;
#[path = "../achievements.rs"]
mod achievements;
#[path = "../achievements_email.rs"]
mod achievements_email;
#[path = "../ai_categorization.rs"]
mod ai_categorization;
#[path = "../ai_categorization_eval.rs"]
mod ai_categorization_eval;
#[path = "../ai_categorization_eval_parity.rs"]
mod ai_categorization_eval_parity;
#[path = "../ai_categorization_parity.rs"]
mod ai_categorization_parity;
#[path = "../ai_categorization_schema.rs"]
mod ai_categorization_schema;
#[path = "../ai_client.rs"]
mod ai_client;
#[path = "../ai_cohort_report.rs"]
mod ai_cohort_report;
#[path = "../ai_cohort_report_parity.rs"]
mod ai_cohort_report_parity;
#[path = "../ai_consent.rs"]
mod ai_consent;
#[path = "../ai_consent_follow_up.rs"]
mod ai_consent_follow_up;
#[path = "../ai_import_columns_parity.rs"]
mod ai_import_columns_parity;
#[path = "../ai_recurring_kinds.rs"]
mod ai_recurring_kinds;
#[path = "../ai_recurring_kinds_parity.rs"]
mod ai_recurring_kinds_parity;
#[path = "../ai_rule_learning.rs"]
mod ai_rule_learning;
#[path = "../ai_rule_learning_parity.rs"]
mod ai_rule_learning_parity;
#[path = "../ai_rule_suggestion_review.rs"]
mod ai_rule_suggestion_review;
#[path = "../ai_rule_suggestion_review_parity.rs"]
mod ai_rule_suggestion_review_parity;
#[path = "../ai_rule_suggestions.rs"]
mod ai_rule_suggestions;
#[path = "../ai_rule_suggestions_parity.rs"]
mod ai_rule_suggestions_parity;
#[path = "../automation_rule_jobs.rs"]
mod automation_rule_jobs;
#[path = "../automation_rules.rs"]
mod automation_rules;
#[path = "../monthly_analysis_parity.rs"]
mod monthly_analysis_parity;
#[path = "../monthly_summaries.rs"]
mod monthly_summaries;
#[path = "../monthly_summary_analysis.rs"]
mod monthly_summary_analysis;
#[path = "../monthly_summary_cards.rs"]
mod monthly_summary_cards;
#[path = "../monthly_summary_email.rs"]
mod monthly_summary_email;
#[path = "../monthly_summary_pages.rs"]
mod monthly_summary_pages;
#[path = "../monthly_summary_preview.rs"]
mod monthly_summary_preview;
#[path = "../monthly_summary_reminder.rs"]
mod monthly_summary_reminder;
#[path = "../monthly_summary_send.rs"]
mod monthly_summary_send;
#[path = "../uncategorized_prompt.rs"]
mod uncategorized_prompt;
