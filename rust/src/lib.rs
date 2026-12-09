#[cfg(all(feature = "test-hooks", not(debug_assertions)))]
compile_error!("the `test-hooks` feature exposes `/_test/*` routes and must never be built in release mode");

mod app;
pub mod config;
pub mod currencies;
pub mod enums;
pub mod http;
pub mod locale;
pub mod models;
pub mod parity;
pub mod pricing;
pub mod routes;
pub mod support;
#[cfg(feature = "test-hooks")]
pub mod test_hooks;
pub mod testing;

pub use app::{HEALTH_CHECK, build, configure};
