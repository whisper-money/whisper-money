//! The OAuth server, over the `oauth_*` tables, signing keys, token format and encryption of the
//! PHP app's (Laravel Passport), so the clients and tokens it issued still work.

pub mod access_token;
pub mod authorization;
pub mod clients;
pub mod defuse;
pub mod grants;
pub mod keys;
pub mod parameters;
pub mod refusal;
pub mod registration;
pub mod tokens;
pub mod transient_token;

use crate::enums::OAuthScope;

use refusal::Refusal;

/// The scopes a space-separated list names, each once, known or the `*` wildcard. `redirect` is
/// where the client can be told of an unknown one.
fn known_scopes(scopes: &str, redirect: Option<&str>) -> Result<Vec<String>, Refusal> {
    let mut known: Vec<String> = Vec::new();
    for scope in scopes.split(' ').filter(|scope| !scope.is_empty()) {
        if scope != "*" && OAuthScope::try_from_value(scope).is_none() {
            return Err(Refusal::invalid_scope(scope, redirect.map(str::to_owned)));
        }
        if !known.iter().any(|other| other == scope) {
            known.push(scope.to_owned());
        }
    }

    Ok(known)
}

/// Issuing tokens and disconnecting an app lock the same rows in different orders: MySQL cancels one
/// of the two, which tries again.
pub const DEADLOCK_ATTEMPTS: u32 = 3;
