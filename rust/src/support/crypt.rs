//! Strings encrypted with a PHP `serialize()` layer (`s:6:"secret";`) under the encryption, which
//! is how the two-factor columns of `users` are stored. `laravel::crypt` reads and writes the
//! encrypted payload itself, so an `Encrypted<String>` column needs none of this.

use laravel::crypt::{self, Encrypter};

use crate::support::serialization::{serialize_string as serialize, unserialize_string};

/// Encrypts a string, PHP-serialized first.
///
/// # Errors
///
/// Fails when the application has no valid key.
pub fn encrypt_serialized(value: &str) -> laravel::Result<String> {
    crypt::encrypt_string(&serialize(value))
}

/// Decrypts a string [`encrypt_serialized`], or the PHP app, wrote.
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
