//! PHP's `encrypt()` and `decrypt()` helpers for strings.
//!
//! `laravel::crypt` already reads and writes Laravel's payload (AES-256-CBC with an HMAC, as
//! `Crypt::encryptString` and the `encrypted` cast write it), so `Encrypted<String>` columns need
//! nothing more. PHP's `encrypt($value)` also serializes the value first, as PHP's `serialize()`
//! does (`s:6:"secret";`), and Fortify stores the two-factor columns of `users` that way. These
//! functions add and remove that layer.

use laravel::crypt::{self, Encrypter};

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
    unserialize(&crypt::decrypt_string(payload)?)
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
    unserialize(&encrypter.decrypt_string(payload)?)
}

/// `serialize($value)` of a PHP string: its length counts bytes, not characters.
fn serialize(value: &str) -> String {
    format!("s:{}:\"{value}\";", value.len())
}

fn unserialize(serialized: &str) -> laravel::Result<String> {
    let invalid = || laravel::Error::msg("the decrypted value isn't a serialized PHP string");

    let rest = serialized.strip_prefix("s:").ok_or_else(invalid)?;
    let (length, rest) = rest.split_once(':').ok_or_else(invalid)?;
    let length: usize = length.parse().map_err(|_| invalid())?;
    let value = rest
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix("\";"))
        .filter(|value| value.len() == length)
        .ok_or_else(invalid)?;

    Ok(value.to_owned())
}

#[cfg(test)]
mod tests {
    use super::{serialize, unserialize};

    #[test]
    fn a_string_serializes_with_its_length_in_bytes() {
        assert_eq!(serialize("Ñandú"), "s:7:\"Ñandú\";");
    }

    #[test]
    fn a_serialized_string_reads_back() {
        assert_eq!(unserialize("s:7:\"Ñandú\";").unwrap(), "Ñandú");
        assert_eq!(unserialize("s:0:\"\";").unwrap(), "");
    }

    #[test]
    fn anything_but_a_serialized_string_is_refused() {
        assert!(unserialize("i:5;").is_err());
        assert!(unserialize("s:4:\"abc\";").is_err());
        assert!(unserialize("JBSWY3DPEHPK3PXP").is_err());
    }
}
