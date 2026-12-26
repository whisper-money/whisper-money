//! `defuse/php-encryption`'s password mode (`Crypto::encryptWithPassword`), which League's server
//! encrypts authorization codes and refresh tokens with, over the raw bytes of `APP_KEY`: a header,
//! a salt, an IV, the AES-256-CTR ciphertext and an HMAC of it all, in lowercase hex.

use std::num::NonZeroU32;

use aes::Aes256;
use ctr::Ctr128BE;
use ctr::cipher::{KeyIvInit, StreamCipher};
use ring::{digest, hkdf, hmac, pbkdf2};

const HEADER: [u8; 4] = [0xDE, 0xF5, 0x02, 0x00];
const SALT_SIZE: usize = 32;
const IV_SIZE: usize = 16;
const MAC_SIZE: usize = 32;
const ITERATIONS: NonZeroU32 = NonZeroU32::new(100_000).unwrap();

/// Encrypts as PHP does, with a random salt and IV.
///
/// # Errors
///
/// Fails when the operating system can't provide random bytes.
pub fn encrypt(plaintext: &str, password: &[u8]) -> laravel::Result<String> {
    let mut salt = [0; SALT_SIZE];
    let mut iv = [0; IV_SIZE];
    getrandom::fill(&mut salt)
        .and_then(|()| getrandom::fill(&mut iv))
        .map_err(|error| laravel::Error::msg(error.to_string()))?;

    Ok(encrypt_with(plaintext, password, &salt, &iv))
}

/// [`encrypt`] with a given salt and IV, so a test can write the very bytes PHP wrote.
#[must_use]
pub fn encrypt_with(plaintext: &str, password: &[u8], salt: &[u8; SALT_SIZE], iv: &[u8; IV_SIZE]) -> String {
    let keys = Keys::derive(password, salt);
    let mut body = plaintext.as_bytes().to_vec();
    keys.apply_keystream(iv, &mut body);

    let mut message = [&HEADER[..], salt, iv, &body].concat();
    let mac = hmac::sign(&keys.authentication, &message);
    message.extend_from_slice(mac.as_ref());

    hex::encode(message)
}

/// The plaintext, or none for anything `password` didn't encrypt.
#[must_use]
pub fn decrypt(ciphertext: &str, password: &[u8]) -> Option<String> {
    let message = hex::decode(ciphertext).ok()?;
    if message.len() < HEADER.len() + SALT_SIZE + IV_SIZE + MAC_SIZE {
        return None;
    }
    let (signed, mac) = message.split_at(message.len() - MAC_SIZE);
    let (salt, rest) = signed.strip_prefix(&HEADER)?.split_at(SALT_SIZE);
    let (iv, body) = rest.split_at(IV_SIZE);

    let keys = Keys::derive(password, salt);
    hmac::verify(&keys.authentication, signed, mac).ok()?;
    let mut body = body.to_vec();
    keys.apply_keystream(iv.try_into().ok()?, &mut body);

    String::from_utf8(body).ok()
}

struct Keys {
    authentication: hmac::Key,
    encryption: [u8; 32],
}

impl Keys {
    fn derive(password: &[u8], salt: &[u8]) -> Self {
        let mut stretched = [0; 32];
        pbkdf2::derive(
            pbkdf2::PBKDF2_HMAC_SHA256,
            ITERATIONS,
            salt,
            digest::digest(&digest::SHA256, password).as_ref(),
            &mut stretched,
        );
        let key = hkdf::Salt::new(hkdf::HKDF_SHA256, salt).extract(&stretched);
        let expand = |info: &[u8]| {
            let mut out = [0; 32];
            key.expand(&[info], hkdf::HKDF_SHA256)
                .and_then(|okm| okm.fill(&mut out))
                .expect("HKDF-SHA256 gives 32 bytes");
            out
        };

        Self {
            authentication: hmac::Key::new(hmac::HMAC_SHA256, &expand(b"DefusePHP|V2|KeyForAuthentication")),
            encryption: expand(b"DefusePHP|V2|KeyForEncryption"),
        }
    }

    fn apply_keystream(&self, iv: &[u8; IV_SIZE], body: &mut [u8]) {
        Ctr128BE::<Aes256>::new(&self.encryption.into(), &(*iv).into()).apply_keystream(body);
    }
}
