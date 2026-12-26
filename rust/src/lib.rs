#[cfg(all(feature = "test-hooks", not(debug_assertions)))]
compile_error!("the `test-hooks` feature exposes `/_test/*` routes and must never be built in release mode");

pub mod actions;
mod app;
pub mod config;
pub mod console;
pub mod currencies;
pub mod enums;
pub mod events;
pub mod features;
pub mod http;
pub mod jobs;
pub mod listeners;
pub mod locale;
pub mod mail;
pub mod mcp;
pub mod models;
pub mod notifications;
pub mod parity;
pub mod pricing;
pub mod queue;
pub mod routes;
pub mod rules;
pub mod services;
pub mod space_resolver;
pub mod support;
#[cfg(feature = "test-hooks")]
pub mod test_hooks;
pub mod testing;
pub mod totp;

pub use app::{HEALTH_CHECK, build, configure};

/// Counts what each thread allocates, for the memory of each request and job sent to Sentry.
#[global_allocator]
static ALLOCATOR: services::memory_usage::CountingAllocator = services::memory_usage::CountingAllocator;
