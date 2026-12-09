mod appearance;
mod auth;
mod handle_inertia_requests;
mod language;
mod last_active;
mod shared_accounts;
mod shared_queries;

pub use appearance::{APPEARANCE_COOKIE, CHART_COLOR_SCHEME_COOKIE, handle_appearance};
pub use auth::{authenticate, redirect_if_authenticated, throttle_login};
pub use handle_inertia_requests::{HandleInertiaRequests, SIDEBAR_COOKIE};
pub use language::{current_language, set_locale};
pub use last_active::track_last_active_at;
pub use shared_accounts::block_shared_account_hijacks;
