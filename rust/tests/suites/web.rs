//! The API, sign-in, settings, dashboards, widgets and every other file. See "Tests and checks" in README.md.

// A test may read the real clock and environment (rust/clippy.toml is about the app).
#![allow(clippy::disallowed_methods)]

#[path = "../support/mod.rs"]
mod support;

#[path = "../ai_connector_parity.rs"]
mod ai_connector_parity;
#[path = "../analytics_routes_parity.rs"]
mod analytics_routes_parity;
#[path = "../api_reference.rs"]
mod api_reference;
#[path = "../api_v1.rs"]
mod api_v1;
#[path = "../api_v1_accounts.rs"]
mod api_v1_accounts;
#[path = "../api_v1_aggregate.rs"]
mod api_v1_aggregate;
#[path = "../api_v1_analytics.rs"]
mod api_v1_analytics;
#[path = "../api_v1_automation_rules.rs"]
mod api_v1_automation_rules;
#[path = "../api_v1_budgets.rs"]
mod api_v1_budgets;
#[path = "../api_v1_categories_labels.rs"]
mod api_v1_categories_labels;
#[path = "../api_v1_cursor.rs"]
mod api_v1_cursor;
#[path = "../api_v1_open_api.rs"]
mod api_v1_open_api;
#[path = "../api_v1_savings_goals.rs"]
mod api_v1_savings_goals;
#[path = "../api_v1_transactions.rs"]
mod api_v1_transactions;
#[path = "../archived_labels.rs"]
mod archived_labels;
#[path = "../auth.rs"]
mod auth;
#[path = "../billing.rs"]
mod billing;
#[path = "../billing_parity.rs"]
mod billing_parity;
#[path = "../cancellation.rs"]
mod cancellation;
#[path = "../cancellation_parity.rs"]
mod cancellation_parity;
#[path = "../dashboard_management.rs"]
mod dashboard_management;
#[path = "../dashboard_page.rs"]
mod dashboard_page;
#[path = "../dashboards.rs"]
mod dashboards;
#[path = "../dashboards_parity.rs"]
mod dashboards_parity;
#[path = "../encryption.rs"]
mod encryption;
#[path = "../env_settings_parity.rs"]
mod env_settings_parity;
#[path = "../error_tracking.rs"]
mod error_tracking;
#[path = "../features.rs"]
mod features;
#[path = "../hashing.rs"]
mod hashing;
#[path = "../label_budget_reassignment.rs"]
mod label_budget_reassignment;
#[path = "../mcp.rs"]
mod mcp;
#[path = "../mcp_parity.rs"]
mod mcp_parity;
#[path = "../mcp_read_tools_parity.rs"]
mod mcp_read_tools_parity;
#[path = "../mcp_write_tools_parity.rs"]
mod mcp_write_tools_parity;
#[path = "../mysql_date_parity.rs"]
mod mysql_date_parity;
#[path = "../oauth_access_tokens_parity.rs"]
mod oauth_access_tokens_parity;
#[path = "../oauth_cookie_parity.rs"]
mod oauth_cookie_parity;
#[path = "../oauth_registration_parity.rs"]
mod oauth_registration_parity;
#[path = "../oauth_server.rs"]
mod oauth_server;
#[path = "../oauth_server_parity.rs"]
mod oauth_server_parity;
#[path = "../onboarding.rs"]
mod onboarding;
#[path = "../pages.rs"]
mod pages;
#[path = "../passwords.rs"]
mod passwords;
#[path = "../php_cache_store.rs"]
mod php_cache_store;
#[path = "../php_remember_cookie.rs"]
mod php_remember_cookie;
#[path = "../php_sessions.rs"]
mod php_sessions;
#[path = "../php_time_parity.rs"]
mod php_time_parity;
#[path = "../policies.rs"]
mod policies;
#[path = "../public_files.rs"]
mod public_files;
#[path = "../public_pages_parity.rs"]
mod public_pages_parity;
#[path = "../query_ceilings.rs"]
mod query_ceilings;
#[path = "../redis_sessions.rs"]
mod redis_sessions;
#[path = "../request_settings_parity.rs"]
mod request_settings_parity;
#[path = "../schema.rs"]
mod schema;
#[path = "../set_locale.rs"]
mod set_locale;
#[path = "../settings_access_tokens.rs"]
mod settings_access_tokens;
#[path = "../settings_accounts.rs"]
mod settings_accounts;
#[path = "../settings_banks.rs"]
mod settings_banks;
#[path = "../settings_categories.rs"]
mod settings_categories;
#[path = "../settings_labels.rs"]
mod settings_labels;
#[path = "../settings_preferences.rs"]
mod settings_preferences;
#[path = "../settings_profile.rs"]
mod settings_profile;
#[path = "../shared_collections.rs"]
mod shared_collections;
#[path = "../shared_files.rs"]
mod shared_files;
#[path = "../shared_props.rs"]
mod shared_props;
#[path = "../spaces.rs"]
mod spaces;
#[path = "../stripe_webhooks.rs"]
mod stripe_webhooks;
#[path = "../stripe_webhooks_parity.rs"]
mod stripe_webhooks_parity;
#[path = "../subscribe.rs"]
mod subscribe;
#[path = "../subscribe_parity.rs"]
mod subscribe_parity;
#[path = "../subscriptions.rs"]
mod subscriptions;
#[path = "../system_widgets.rs"]
mod system_widgets;
#[path = "../telemetry.rs"]
mod telemetry;
#[path = "../test_hooks.rs"]
mod test_hooks;
#[path = "../trial.rs"]
mod trial;
#[path = "../trial_parity.rs"]
mod trial_parity;
#[path = "../two_factor_challenge.rs"]
mod two_factor_challenge;
#[path = "../two_factor_settings.rs"]
mod two_factor_settings;
#[path = "../user_records.rs"]
mod user_records;
#[path = "../user_settings.rs"]
mod user_settings;
#[path = "../users.rs"]
mod users;
#[path = "../validation_messages_parity.rs"]
mod validation_messages_parity;
#[path = "../vite_tags.rs"]
mod vite_tags;
#[path = "../web_middleware_parity.rs"]
mod web_middleware_parity;
#[path = "../widget_compiler.rs"]
mod widget_compiler;
#[path = "../widget_data_gateway.rs"]
mod widget_data_gateway;
#[path = "../widget_data_parity.rs"]
mod widget_data_parity;
#[path = "../widget_definitions.rs"]
mod widget_definitions;
#[path = "../widget_manifests.rs"]
mod widget_manifests;
#[path = "../widget_manifests_parity.rs"]
mod widget_manifests_parity;
#[path = "../widget_revisions.rs"]
mod widget_revisions;
#[path = "../widget_revisions_parity.rs"]
mod widget_revisions_parity;
#[path = "../widget_writes_parity.rs"]
mod widget_writes_parity;
