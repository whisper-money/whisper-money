//! The OAuth server that replaces Passport, over the same `oauth_*` tables, signing keys and token
//! format, so an access token either backend issued works on the other.

pub mod access_token;
mod keys;
