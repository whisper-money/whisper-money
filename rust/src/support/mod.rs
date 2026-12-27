//! Helpers the PHP app gets from PHP or Laravel's own support code, ported where `laravel-rust`
//! has no equivalent.

pub mod commonmark;
pub mod crypt;
pub mod dates;
pub mod email;
pub mod figures;
pub mod html;
mod html_entities;
pub mod money;
pub mod mysql_date;
pub mod ordered_uuid;
pub mod ownership_share;
pub mod period_selection;
pub mod php_cache;
pub mod php_json;
pub mod php_random;
pub mod php_serialize;
pub mod php_sessions;
pub mod php_str;
pub mod php_time;
pub mod php_url;
pub mod php_value;
pub mod rate_limiter;
pub mod redis_sessions;
pub mod request_exception;
pub mod rs256;
pub mod sleep;
pub mod string_input;
pub mod timebox;
pub mod timezone;
mod timezone_aliases;
mod timezone_countries;
mod transliterations;
pub mod vite;

use sha2::{Digest, Sha256};

/// PHP's `hash('sha256', $bytes)`: the lowercase hex digest.
#[must_use]
pub fn sha256(bytes: impl AsRef<[u8]>) -> String {
    hex::encode(Sha256::digest(bytes))
}
