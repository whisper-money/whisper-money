//! PHP's `encrypt()` and `decrypt()` helpers for strings.
//!
//! `laravel::crypt` already reads and writes Laravel's payload (AES-256-CBC with an HMAC, as
//! `Crypt::encryptString` and the `encrypted` cast write it), so `Encrypted<String>` columns need
//! nothing more. PHP's `encrypt($value)` also serializes the value first, as PHP's `serialize()`
//! does (`s:6:"secret";`), and Fortify stores the two-factor columns of `users` that way. These
//! functions add and remove that layer.

use laravel::crypt::{self, Encrypter};

use crate::support::php_serialize::{serialize_string as serialize, unserialize_string};

/// Encrypts a string as PHP's `encrypt($value)` does, so PHP's `decrypt()` reads it back.
///
/// # Errors
///
/// Fails when the application has no valid key.
pub fn encrypt_serialized(value: &str) -> laravel::Result<String> {
    crypt::encrypt_string(&serialize(value))
}

/// Decrypts a string PHP's `encrypt($value)` wrote.
///
/// # Errors
///
/// Fails when the payload doesn't decrypt, or doesn't hold a serialized string.
pub fn decrypt_serialized(payload: &str) -> laravel::Result<String> {
    unserialize_string(&crypt::decrypt_string(payload)?)
        .ok_or_else(|| laravel::Error::msg("the decrypted value isn't a serialized PHP string"))
}

/// Like [`encrypt_serialized`], with an encrypter of its own rather than the application's.
///
/// # Errors
///
/// Fails when the operating system can't provide random bytes.
pub fn encrypt_serialized_with(encrypter: &Encrypter, value: &str) -> laravel::Result<String> {
    Ok(encrypter.encrypt_string(&serialize(value))?)
}

/// Like [`decrypt_serialized`], with an encrypter of its own rather than the application's.
///
/// # Errors
///
/// Fails when the payload doesn't decrypt, or doesn't hold a serialized string.
pub fn decrypt_serialized_with(encrypter: &Encrypter, payload: &str) -> laravel::Result<String> {
    unserialize_string(&encrypter.decrypt_string(payload)?)
        .ok_or_else(|| laravel::Error::msg("the decrypted value isn't a serialized PHP string"))
}
