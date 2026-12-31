//! Accounts, transactions, bank connections and their providers. See "Tests and checks" in README.md.

// A test may read the real clock and environment (rust/clippy.toml is about the app).
#![allow(clippy::disallowed_methods)]

#[path = "../support/mod.rs"]
mod support;

#[path = "../account_balances.rs"]
mod account_balances;
#[path = "../account_details.rs"]
mod account_details;
#[path = "../account_forms_parity.rs"]
mod account_forms_parity;
#[path = "../account_page.rs"]
mod account_page;
#[path = "../account_types.rs"]
mod account_types;
#[path = "../accounts.rs"]
mod accounts;
#[path = "../accounts_page.rs"]
mod accounts_page;
#[path = "../api_key_clients.rs"]
mod api_key_clients;
#[path = "../api_key_connect_parity.rs"]
mod api_key_connect_parity;
#[path = "../app_open_sync_providers.rs"]
mod app_open_sync_providers;
#[path = "../app_open_sync_status.rs"]
mod app_open_sync_status;
#[path = "../balance_lookup.rs"]
mod balance_lookup;
#[path = "../bank_logo.rs"]
mod bank_logo;
#[path = "../banking_balance_sync.rs"]
mod banking_balance_sync;
#[path = "../banking_connections.rs"]
mod banking_connections;
#[path = "../banking_mails.rs"]
mod banking_mails;
#[path = "../banking_online_sync.rs"]
mod banking_online_sync;
#[path = "../banking_sync_job.rs"]
mod banking_sync_job;
#[path = "../banking_sync_job_parity.rs"]
mod banking_sync_job_parity;
#[path = "../banking_sync_parity.rs"]
mod banking_sync_parity;
#[path = "../banking_sync_superseded.rs"]
mod banking_sync_superseded;
#[path = "../banking_sync_sweep.rs"]
mod banking_sync_sweep;
#[path = "../banking_sync_sweep_parity.rs"]
mod banking_sync_sweep_parity;
#[path = "../banking_sync_telemetry.rs"]
mod banking_sync_telemetry;
#[path = "../banking_transaction_formatting.rs"]
mod banking_transaction_formatting;
#[path = "../banking_transaction_sync.rs"]
mod banking_transaction_sync;
#[path = "../binance.rs"]
mod binance;
#[path = "../bitpanda.rs"]
mod bitpanda;
#[path = "../coinbase.rs"]
mod coinbase;
#[path = "../connection_credentials.rs"]
mod connection_credentials;
#[path = "../connection_credentials_parity.rs"]
mod connection_credentials_parity;
#[path = "../credit_card_schedule.rs"]
mod credit_card_schedule;
#[path = "../credit_card_statements.rs"]
mod credit_card_statements;
#[path = "../currency_api.rs"]
mod currency_api;
#[path = "../enable_banking_page_budget.rs"]
mod enable_banking_page_budget;
#[path = "../enable_banking_provider.rs"]
mod enable_banking_provider;
#[path = "../exchange_rates.rs"]
mod exchange_rates;
#[path = "../full_import_eligibility.rs"]
mod full_import_eligibility;
#[path = "../full_import_run.rs"]
mod full_import_run;
#[path = "../historical_balances.rs"]
mod historical_balances;
#[path = "../import_column_suggestions.rs"]
mod import_column_suggestions;
#[path = "../indexa_capital.rs"]
mod indexa_capital;
#[path = "../integration_requests.rs"]
mod integration_requests;
#[path = "../interactive_brokers.rs"]
mod interactive_brokers;
#[path = "../kraken.rs"]
mod kraken;
#[path = "../latam_plan.rs"]
mod latam_plan;
#[path = "../ledger_forms_parity.rs"]
mod ledger_forms_parity;
#[path = "../open_banking_authorization.rs"]
mod open_banking_authorization;
#[path = "../open_banking_authorization_parity.rs"]
mod open_banking_authorization_parity;
#[path = "../open_banking_connections.rs"]
mod open_banking_connections;
#[path = "../open_banking_connections_parity.rs"]
mod open_banking_connections_parity;
#[path = "../transaction_bulk.rs"]
mod transaction_bulk;
#[path = "../transaction_listener_registration.rs"]
mod transaction_listener_registration;
#[path = "../transaction_renames.rs"]
mod transaction_renames;
#[path = "../transaction_shares_parity.rs"]
mod transaction_shares_parity;
#[path = "../transaction_splits_export.rs"]
mod transaction_splits_export;
#[path = "../transaction_writes.rs"]
mod transaction_writes;
#[path = "../transactions.rs"]
mod transactions;
#[path = "../transactions_list.rs"]
mod transactions_list;
#[path = "../wise.rs"]
mod wise;
