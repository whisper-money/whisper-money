//! Fortify's `TwoFactorAuthenticationProvider` over PragmaRX's `Google2FA`, with its defaults:
//! RFC 6238 codes of 6 digits from HMAC-SHA1 over 30-second steps, accepted one step either side,
//! and secrets of 16 base32 characters. Codes, secrets and the `otpauth://` URL are the PHP app's,
//! so authenticator apps set up on either backend keep working on the other.

use hmac::{Hmac, KeyInit, Mac};
use laravel::cache;
use laravel::prelude::*;
use md5::{Digest, Md5};
use qrcode::{Color, EcLevel, QrCode};
use sha1::Sha1;
use subtle::ConstantTimeEq;

/// Google2FA's base32 alphabet (RFC 4648).
const BASE32: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

/// Fortify's `fortify-options.two-factor-authentication.secret-length` default.
const SECRET_LENGTH: usize = 16;

const DIGITS: u32 = 6;
const STEP_SECONDS: i64 = 30;

/// How many steps either side of the current one a code is accepted for: Google2FA's default, which
/// the PHP app doesn't change (`config/fortify.php` leaves `window` commented out).
const WINDOW: i64 = 1;

/// The side of Fortify's QR code, in pixels, and its colours (`twoFactorQrCodeSvg()`).
const QR_SIZE: usize = 192;
const QR_BACKGROUND: &str = "#ffffff";
const QR_FOREGROUND: &str = "#2d3748";

/// Letters and digits, as Laravel's `Str::random()` draws from.
const ALPHANUMERIC: &[u8; 62] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";

/// A new secret, as Google2FA's `generateSecretKey(16)` makes it: 16 base32 characters.
///
/// # Errors
///
/// Fails when the operating system can't provide random bytes.
pub fn generate_secret_key() -> laravel::Result<String> {
    random_string(BASE32, SECRET_LENGTH)
}

/// One of the eight recovery codes Fortify's `RecoveryCode::generate()` makes:
/// `Str::random(10).'-'.Str::random(10)`.
///
/// # Errors
///
/// Fails when the operating system can't provide random bytes.
pub fn generate_recovery_code() -> laravel::Result<String> {
    Ok(format!(
        "{}-{}",
        random_string(ALPHANUMERIC, 10)?,
        random_string(ALPHANUMERIC, 10)?
    ))
}

/// `length` characters drawn uniformly from `alphabet` with the operating system's random source.
/// Bytes at or above the largest multiple of the alphabet's size are skipped, so no character is
/// likelier than another.
fn random_string(alphabet: &[u8], length: usize) -> laravel::Result<String> {
    let limit = 256 - 256 % alphabet.len();
    let mut string = String::with_capacity(length);
    let mut bytes = [0u8; 64];

    while string.len() < length {
        getrandom::fill(&mut bytes).map_err(|error| laravel::Error::msg(error.to_string()))?;
        string.extend(
            bytes
                .iter()
                .map(|&byte| usize::from(byte))
                .filter(|&byte| byte < limit)
                .take(length - string.len())
                .map(|byte| char::from(alphabet[byte % alphabet.len()])),
        );
    }

    Ok(string)
}

/// Whether `code` is the secret's code for now, one step before or one after, and hasn't been
/// accepted already: Fortify's `TwoFactorAuthenticationProvider::verify()`.
///
/// As in PHP, an accepted code is remembered in the cache for a minute under
/// `fortify.2fa_codes.<md5 of the code>`, with the step it was accepted at, and is then only
/// accepted for a later step. Like PHP, the key is the code alone, not the user's, and reading the
/// remembered step and storing the new one aren't atomic: two requests racing with the same code
/// within milliseconds may both pass.
///
/// # Errors
///
/// Fails when the secret isn't valid base32 of at least 8 characters (PHP throws too), or the cache
/// can't be read or written.
pub async fn verify(secret: &str, code: &str) -> laravel::Result<bool> {
    let key = format!("fortify.2fa_codes.{}", hex::encode(Md5::digest(code.as_bytes())));
    let previous: Option<i64> = cache::get(&key).await?;
    let now = current_step();

    let Some(step) = find_valid_step(secret, code, now, previous)? else {
        return Ok(false);
    };

    // Google2FA's `verifyKeyNewer()` returns `true`, not the step, when nothing was remembered yet,
    // and Fortify then stores the current step instead.
    let accepted = if previous.is_some() { step } else { now };
    cache::put(&key, accepted, 1.minutes()).await?;

    Ok(true)
}

/// The first step in the window whose code is `code`, starting after `previous` when given:
/// Google2FA's `findValidOTP()`. Every step in range is computed and compared in constant time,
/// whether or not an earlier one matched, so how long this takes doesn't depend on which one did.
fn find_valid_step(secret: &str, code: &str, now: i64, previous: Option<i64>) -> laravel::Result<Option<i64>> {
    let start = previous.map_or(now - WINDOW, |previous| (now - WINDOW).max(previous + 1));
    let mut found = None;

    for step in start..=now + WINDOW {
        let matches = bool::from(totp(secret, step)?.as_bytes().ct_eq(code.as_bytes()));
        if matches && found.is_none() {
            found = Some(step);
        }
    }

    Ok(found)
}

/// Google2FA's `getTimestamp()`: the current 30-second step since the Unix epoch.
fn current_step() -> i64 {
    laravel::now().timestamp().as_second().div_euclid(STEP_SECONDS)
}

/// The secret's code for a step: Google2FA's `oathTotp()` (RFC 6238 with HMAC-SHA1).
///
/// # Errors
///
/// Fails when the secret isn't valid base32 of at least 8 characters.
pub fn totp(secret: &str, step: i64) -> laravel::Result<String> {
    let key = base32_decode(secret)?;
    let mut mac = Hmac::<Sha1>::new_from_slice(&key).map_err(|error| laravel::Error::msg(error.to_string()))?;
    mac.update(&step.to_be_bytes());
    let hash = mac.finalize().into_bytes();

    let offset = usize::from(hash[hash.len() - 1] & 0xf);
    let truncated =
        u32::from_be_bytes([hash[offset], hash[offset + 1], hash[offset + 2], hash[offset + 3]]) & 0x7fff_ffff;

    Ok(format!(
        "{:0width$}",
        truncated % 10u32.pow(DIGITS),
        width = DIGITS as usize
    ))
}

/// Google2FA's `base32Decode()`: case-insensitive, at least 8 characters, no padding. Trailing
/// bits that don't fill a byte are dropped.
fn base32_decode(secret: &str) -> laravel::Result<Vec<u8>> {
    let secret = secret.to_ascii_uppercase();
    if secret.len() < 8 {
        return Err(laravel::Error::msg("the two-factor secret is too short"));
    }

    let mut bytes = Vec::with_capacity(secret.len() * 5 / 8);
    let (mut buffer, mut bits) = (0u32, 0u32);
    for character in secret.bytes() {
        let value = BASE32
            .iter()
            .position(|&letter| letter == character)
            .ok_or_else(|| laravel::Error::msg("the two-factor secret isn't base32"))?;
        buffer = (buffer << 5) | u32::try_from(value).expect("a position in a 32-letter alphabet fits a u32");
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            bytes.push(((buffer >> bits) & 0xff) as u8);
        }
    }

    Ok(bytes)
}

/// The URL an authenticator app scans: Google2FA's `getQRCodeUrl()`, with the app's name as the
/// issuer and the user's email as the account.
#[must_use]
pub fn qr_code_url(company: &str, holder: &str, secret: &str) -> String {
    let company = rawurlencode(company);

    format!(
        "otpauth://totp/{company}:{}?secret={secret}&issuer={company}&algorithm=SHA1&digits={DIGITS}&period={STEP_SECONDS}",
        rawurlencode(holder)
    )
}

/// The QR code of `url` as an inline SVG of 192 pixels without a margin, dark slate on white:
/// Fortify's `twoFactorQrCodeSvg()`. The markup differs from BaconQrCode's (one path instead of a
/// path per module run), not what it encodes.
///
/// # Errors
///
/// Fails when the URL is too long for a QR code.
pub fn qr_code_svg(url: &str) -> laravel::Result<String> {
    let code =
        QrCode::with_error_correction_level(url, EcLevel::L).map_err(|error| laravel::Error::msg(error.to_string()))?;
    let width = code.width();

    let path: String = code
        .to_colors()
        .iter()
        .enumerate()
        .filter(|(_, color)| **color == Color::Dark)
        .map(|(index, _)| format!("M{} {}h1v1h-1z", index % width, index / width))
        .collect();

    Ok(format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" version="1.1" width="{QR_SIZE}" height="{QR_SIZE}" viewBox="0 0 {width} {width}" shape-rendering="crispEdges"><rect width="{width}" height="{width}" fill="{QR_BACKGROUND}"/><path fill="{QR_FOREGROUND}" d="{path}"/></svg>"#
    ))
}

/// PHP's `rawurlencode()`: everything but letters, digits and `-_.~` is percent-encoded.
fn rawurlencode(value: &str) -> String {
    value
        .bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => char::from(byte).to_string(),
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{BASE32, base32_decode, generate_recovery_code, generate_secret_key, qr_code_url, rawurlencode, totp};

    /// RFC 6238's SHA-1 test vectors, for the 20-byte key `12345678901234567890` (base32 below),
    /// cut to six digits as Google2FA does.
    #[test]
    fn random_strings_draw_from_their_alphabet() {
        let secret = generate_secret_key().unwrap();
        let code = generate_recovery_code().unwrap();

        assert!(secret.len() == 16 && secret.bytes().all(|byte| BASE32.contains(&byte)));
        assert!(code.len() == 21 && code.as_bytes()[10] == b'-');
        assert!(
            code.bytes()
                .filter(|&byte| byte != b'-')
                .all(|byte| byte.is_ascii_alphanumeric())
        );
    }

    #[test]
    fn codes_match_the_rfc_test_vectors() {
        let secret = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ";

        assert_eq!(totp(secret, 59 / 30).unwrap(), "287082");
        assert_eq!(totp(secret, 1_111_111_109 / 30).unwrap(), "081804");
        assert_eq!(totp(secret, 1_234_567_890 / 30).unwrap(), "005924");
        assert_eq!(totp(secret, 2_000_000_000 / 30).unwrap(), "279037");
    }

    #[test]
    fn base32_decodes_case_insensitively_and_refuses_what_google2fa_refuses() {
        assert_eq!(base32_decode("JBSWY3DPEHPK3PXP").unwrap(), b"Hello!\xde\xad\xbe\xef");
        assert_eq!(base32_decode("jbswy3dpehpk3pxp").unwrap(), b"Hello!\xde\xad\xbe\xef");
        assert!(base32_decode("JBSWY3D").is_err());
        assert!(base32_decode("JBSWY3DPEHPK3PX1").is_err());
    }

    #[test]
    fn the_url_encodes_like_php() {
        assert_eq!(rawurlencode("Whisper Money"), "Whisper%20Money");
        assert_eq!(rawurlencode("a+b@x.io"), "a%2Bb%40x.io");
        assert_eq!(
            qr_code_url("Whisper Money", "ana@example.com", "JBSWY3DPEHPK3PXP"),
            "otpauth://totp/Whisper%20Money:ana%40example.com?secret=JBSWY3DPEHPK3PXP&issuer=Whisper%20Money&algorithm=SHA1&digits=6&period=30"
        );
    }
}
