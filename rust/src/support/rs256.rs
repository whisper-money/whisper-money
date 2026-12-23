//! JWTs signed with an RSA key (RS256).

use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use ring::rand::SystemRandom;
use ring::signature::{RSA_PKCS1_SHA256, RsaKeyPair};

/// What a PEM holds, in DER.
#[must_use]
pub fn der_of(pem: &str) -> Option<Vec<u8>> {
    let base64: String = pem
        .lines()
        .map(str::trim)
        .filter(|line| !line.starts_with("-----"))
        .collect();

    STANDARD.decode(base64).ok()
}

/// The RSA key in a PEM: PKCS#8 (`BEGIN PRIVATE KEY`) or PKCS#1 (`BEGIN RSA PRIVATE KEY`).
#[must_use]
pub fn private_key(pem: &str) -> Option<RsaKeyPair> {
    let der = der_of(pem)?;

    if pem.contains("BEGIN RSA PRIVATE KEY") {
        RsaKeyPair::from_der(&der)
    } else {
        RsaKeyPair::from_pkcs8(&der)
    }
    .ok()
}

/// The JWT of this header and these claims, both JSON.
#[must_use]
pub fn jwt(key: &RsaKeyPair, header: &str, claims: &str) -> Option<String> {
    let signed = format!("{}.{}", URL_SAFE_NO_PAD.encode(header), URL_SAFE_NO_PAD.encode(claims));
    let mut signature = vec![0; key.public().modulus_len()];
    key.sign(
        &RSA_PKCS1_SHA256,
        &SystemRandom::new(),
        signed.as_bytes(),
        &mut signature,
    )
    .ok()?;

    Some(format!("{signed}.{}", URL_SAFE_NO_PAD.encode(signature)))
}
