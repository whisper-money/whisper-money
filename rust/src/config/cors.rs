use laravel::config;
use laravel::config::cors::{Allowed, Cors};
use laravel::http::header::HeaderName;
use laravel::time::ToSpan;

/// The response headers a browser client may read, lowercase as header names are stored: PHP
/// writes them as configured (`X-RateLimit-Limit, …`), which [`EXPOSED_HEADERS_AS_CONFIGURED`]
/// restores.
const EXPOSED_HEADERS: [&str; 5] = [
    "x-ratelimit-limit",
    "x-ratelimit-remaining",
    "x-ratelimit-reset",
    "retry-after",
    "idempotent-replayed",
];

/// `Access-Control-Expose-Headers` as PHP sends it.
pub const EXPOSED_HEADERS_AS_CONFIGURED: &str =
    "X-RateLimit-Limit, X-RateLimit-Remaining, X-RateLimit-Reset, Retry-After, Idempotent-Replayed";

/// `config/cors.php`: only the public API is open cross-origin, to any origin, without
/// credentials (it authenticates with bearer tokens alone); the internal session API stays
/// same-origin.
#[config::section]
fn cors() -> Cors {
    Cors {
        paths: vec!["api/v1".to_owned(), "api/v1/*".to_owned()],
        methods: Allowed::Any,
        origins: Allowed::Any,
        origin_patterns: Vec::new(),
        headers: Allowed::Any,
        exposed_headers: EXPOSED_HEADERS.map(HeaderName::from_static).to_vec(),
        max_age: Some(86_400.seconds().into()),
        credentials: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_exposed_headers_are_written_as_configured() {
        assert_eq!(EXPOSED_HEADERS.join(", "), EXPOSED_HEADERS_AS_CONFIGURED.to_lowercase());
    }
}
