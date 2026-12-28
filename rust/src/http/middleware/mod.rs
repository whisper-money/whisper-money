mod abandoned_requests;
mod api_v1;
mod app_open_sync;
mod appearance;
mod assets;
mod auth;
mod deleted_rows;
mod gates;
mod handle_inertia_requests;
mod language;
mod last_active;
mod mcp;
mod remember_cookie;
mod preloaded_assets;
mod sentry;
mod shared_accounts;
pub(crate) mod shared_collections;
mod shared_queries;
mod throttle;
mod unrouted_paths;

pub use abandoned_requests::{finished, run_to_the_end};
pub use api_v1::{
    ApiCaller, authenticate_api_request, ensure_api_access, handle_idempotency_key, normalize_api_responses,
    read_json_bodies_as_fields, record_api_request, reject_malformed_api_ids, required_ability,
    throttle_api_requests_by_ip, throttle_api_v1, throttle_by_ip,
};
pub use app_open_sync::sync_banks_on_app_open;
pub use appearance::{APPEARANCE_COOKIE, CHART_COLOR_SCHEME_COOKIE, appearance, handle_appearance};
pub use assets::{cache_fingerprinted_assets, default_cache_control, gzip};
pub use auth::{
    CONFIRMED_AT, authenticate, ensure_email_is_verified, login_key, redirect_if_authenticated, require_password,
    seconds_since_confirmed, throttle_import_column_suggestions, throttle_login, throttle_onboarding_import_link,
    throttle_password_confirmation, throttle_transaction_export, throttle_two_factor, throttle_widget_errors,
    throttle_widget_state, turn_away_guest,
};
pub use deleted_rows::{
    bind_personal_access_token, hide_deleted_accounts, hide_deleted_automation_rules, hide_deleted_banking_connections,
    hide_deleted_budgets, hide_deleted_categories, hide_deleted_labels, hide_deleted_savings_goals,
    hide_deleted_transactions,
};
pub(crate) use gates::to_paywall;
pub use gates::{
    deny_framing, ensure_forecast_is_active, ensure_onboarding_complete, ensure_open_banking_configured,
    ensure_user_is_admin, ensure_user_is_subscribed,
};
pub use handle_inertia_requests::{HandleInertiaRequests, SIDEBAR_COOKIE, pin_language};
pub use language::{current_language, set_locale};
pub use last_active::track_last_active_at;
pub use mcp::{
    authenticate_mcp_oauth, authenticate_mcp_token, throttle_mcp, validate_mcp_headers, validate_mcp_origin,
};
pub use remember_cookie::{LEGACY_REMEMBER_COOKIE, accept_legacy_remember_cookie};
pub use preloaded_assets::add_link_headers_for_preloaded_assets;
pub use sentry::{set_sentry_request, set_sentry_route, set_sentry_user};
pub use shared_accounts::{block_demo, block_shared, block_shared_account_hijacks};
pub use throttle::Throttle;
pub use unrouted_paths::{reject_unreadable_paths, reject_unrouted_paths};
