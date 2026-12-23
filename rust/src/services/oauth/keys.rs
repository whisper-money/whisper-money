//! Passport's signing keys, in the PEM files `passport:keys` writes or their environment variables.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use ring::signature::{RSA_PKCS1_2048_8192_SHA256, UnparsedPublicKey};

use crate::config::oauth::OAuth;

/// The DER of `AlgorithmIdentifier { rsaEncryption, NULL }`'s contents.
const RSA_ENCRYPTION: &[u8] = &[
    0x06, 0x09, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x01, 0x05, 0x00,
];
const SEQUENCE: u8 = 0x30;
const BIT_STRING: u8 = 0x03;

/// The RS256 key access tokens are verified with: `PassportServiceProvider::makeCryptKey('public')`.
///
/// # Errors
///
/// Fails when no key is configured or it isn't an RSA public key.
pub fn public_key() -> laravel::Result<UnparsedPublicKey<Vec<u8>>> {
    let config = laravel::config();
    let configured = config.section::<OAuth>().public_key.clone().unwrap_or_default();
    let pem = if configured.is_empty() {
        std::fs::read_to_string(config.app.storage_path("oauth-public.key"))
            .map_err(|error| laravel::Error::msg(format!("The OAuth public key can't be read: {error}")))?
    } else {
        configured.replace("\\n", "\n")
    };
    let key =
        rsa_public_key(&pem).ok_or_else(|| laravel::Error::msg("The OAuth public key isn't an RSA key in PEM"))?;

    Ok(UnparsedPublicKey::new(&RSA_PKCS1_2048_8192_SHA256, key))
}

/// The PKCS#1 `RSAPublicKey` ring wants, out of a PEM `PUBLIC KEY` (which wraps it with its
/// algorithm) or `RSA PUBLIC KEY` (which is it).
fn rsa_public_key(pem: &str) -> Option<Vec<u8>> {
    let base64: String = pem
        .lines()
        .map(str::trim)
        .filter(|line| !line.starts_with("-----"))
        .collect();
    let der = STANDARD.decode(base64).ok()?;
    if pem.contains("BEGIN RSA PUBLIC KEY") {
        return Some(der);
    }

    let (key_info, _) = der_element(&der, SEQUENCE)?;
    let (algorithm, rest) = der_element(key_info, SEQUENCE)?;
    let (bits, _) = der_element(rest, BIT_STRING)?;

    (algorithm == RSA_ENCRYPTION)
        .then(|| bits.strip_prefix(&[0]).map(<[u8]>::to_vec))
        .flatten()
}

/// The contents of the DER element `der` starts with, when it has this tag, and what follows it.
fn der_element(der: &[u8], tag: u8) -> Option<(&[u8], &[u8])> {
    let (&found, rest) = der.split_first()?;
    let (&first, rest) = rest.split_first()?;
    let (length, rest) = if first < 0x80 {
        (usize::from(first), rest)
    } else {
        let (bytes, rest) = rest.split_at_checked(usize::from(first & 0x7f))?;
        let length = bytes.iter().try_fold(0_usize, |length, &byte| {
            Some(length.checked_mul(256)? | usize::from(byte))
        })?;

        (length, rest)
    };

    (found == tag).then(|| rest.split_at_checked(length)).flatten()
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;

    #[test]
    fn reads_the_same_key_from_either_pem_and_nothing_from_another() {
        let fixture: Value =
            serde_json::from_str(include_str!("../../../tests/fixtures/oauth-access-tokens-by-php.json")).unwrap();
        let wrapped = fixture["public_key"].as_str().unwrap();
        let key = rsa_public_key(wrapped).unwrap();
        let bare = format!(
            "-----BEGIN RSA PUBLIC KEY-----\n{}\n-----END RSA PUBLIC KEY-----\n",
            STANDARD.encode(&key)
        );

        assert_eq!(rsa_public_key(&bare).unwrap(), key);
        assert_eq!(rsa_public_key(&bare.replace("RSA PUBLIC", "PUBLIC")), None);
        assert_eq!(rsa_public_key("storage/oauth-public.key"), None);
    }
}
