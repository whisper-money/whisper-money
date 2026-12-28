//! Helpers the PHP app gets from PHP or Laravel's own support code, ported where `laravel-rust`
//! has no equivalent.

pub mod cache_store;
pub mod commonmark;
pub mod crypt;
pub mod date_parsing;
pub mod dates;
pub mod email;
pub mod figures;
pub mod html;
mod html_entities;
pub mod json_encoding;
pub mod loose_casts;
pub mod mersenne_twister;
pub mod money;
pub mod mysql_date;
pub mod ordered_uuid;
pub mod ownership_share;
pub mod period_selection;
pub mod rate_limiter;
pub mod redis_sessions;
pub mod request_exception;
pub mod rs256;
pub mod serialization;
pub mod session_store;
pub mod sleep;
pub mod string_input;
pub mod strings;
pub mod timebox;
pub mod timezone;
mod timezone_aliases;
mod timezone_countries;
mod transliterations;
pub mod url_parts;
pub mod vite;

use sha2::{Digest, Sha256};

/// PHP's `hash('sha256', $bytes)`: the lowercase hex digest.
#[must_use]
pub fn sha256(bytes: impl AsRef<[u8]>) -> String {
    hex::encode(Sha256::digest(bytes))
}
