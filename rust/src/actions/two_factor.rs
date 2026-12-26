//! Fortify's two-factor actions (`EnableTwoFactorAuthentication`, `ConfirmTwoFactorAuthentication`,
//! `DisableTwoFactorAuthentication`, `GenerateNewRecoveryCodes`) and the recovery-code half of
//! its `TwoFactorAuthenticatable` trait.
//!
//! The columns are stored as Fortify stores them: `two_factor_secret` holds the base32 secret and
//! `two_factor_recovery_codes` the JSON list of codes, each encrypted with PHP's `encrypt()`
//! (serialized first), so users who set up two-factor on either backend keep it on the other.

use laravel::model::update;
use subtle::ConstantTimeEq;

use crate::events::{
    RecoveryCodeReplaced, RecoveryCodesGenerated, TwoFactorAuthenticationConfirmed, TwoFactorAuthenticationDisabled,
    TwoFactorAuthenticationEnabled,
};
use crate::models::User;
use crate::parity;
use crate::support::crypt::{decrypt_serialized, encrypt_serialized};
use crate::totp;

/// How many recovery codes a user gets.
const RECOVERY_CODES: usize = 8;

/// Gives the user a new secret and recovery codes, unless they already have a secret and `force`
/// is off. Two-factor stays off until it is [confirmed](confirm).
///
/// # Errors
///
/// Fails when no secret can be generated or encrypted, or the user can't be saved.
pub async fn enable(user: &mut User, force: bool) -> laravel::Result<()> {
    if present(user.two_factor_secret.as_deref()).is_some() && !force {
        return Ok(());
    }

    let secret = encrypt_serialized(&totp::generate_secret_key()?)?;
    let recovery_codes = encrypt_serialized(&new_recovery_codes()?)?;
    update!(user {
        two_factor_secret: Some(secret),
        two_factor_recovery_codes: Some(recovery_codes),
    })
    .await?;

    TwoFactorAuthenticationEnabled { user: user.clone() }.dispatch().await
}

/// Turns two-factor on when `code` is the pending secret's current code, and says whether it was.
///
/// # Errors
///
/// Fails when the secret doesn't decrypt or the user can't be saved.
pub async fn confirm(user: &mut User, code: Option<&str>) -> laravel::Result<bool> {
    if !verify_code(user, code).await? {
        return Ok(false);
    }

    update!(user {
        two_factor_confirmed_at: Some(laravel::now().timestamp()),
    })
    .await?;
    TwoFactorAuthenticationConfirmed { user: user.clone() }
        .dispatch()
        .await?;

    Ok(true)
}

/// Whether `code` is the user's current code, not used yet: the check Fortify's
/// `ConfirmTwoFactorAuthentication` and `TwoFactorLoginRequest::hasValidCode()` make. A missing
/// secret or code is never valid.
///
/// # Errors
///
/// Fails when the secret doesn't decrypt or the replay cache can't be reached.
pub async fn verify_code(user: &User, code: Option<&str>) -> laravel::Result<bool> {
    let (Some(secret), Some(code)) = (present(user.two_factor_secret.as_deref()), present(code)) else {
        return Ok(false);
    };

    totp::verify(&decrypt_serialized(secret)?, code).await
}

/// Turns two-factor off, forgetting the secret, the recovery codes and the confirmation.
///
/// # Errors
///
/// Fails when the user can't be saved.
pub async fn disable(user: &mut User) -> laravel::Result<()> {
    if user.two_factor_secret.is_none()
        && user.two_factor_recovery_codes.is_none()
        && user.two_factor_confirmed_at.is_none()
    {
        return Ok(());
    }

    update!(user {
        two_factor_secret: None::<String>,
        two_factor_recovery_codes: None::<String>,
        two_factor_confirmed_at: None,
    })
    .await?;

    TwoFactorAuthenticationDisabled { user: user.clone() }.dispatch().await
}

/// Replaces the user's eight recovery codes with new ones.
///
/// # Errors
///
/// Fails when the codes can't be encrypted or the user can't be saved.
pub async fn generate_new_recovery_codes(user: &mut User) -> laravel::Result<()> {
    let recovery_codes = encrypt_serialized(&new_recovery_codes()?)?;
    update!(user {
        two_factor_recovery_codes: Some(recovery_codes),
    })
    .await?;

    RecoveryCodesGenerated { user: user.clone() }.dispatch().await
}

/// The user's recovery codes, or none when they have none: `recoveryCodes()`.
///
/// # Errors
///
/// Fails when the stored codes don't decrypt to a JSON list of strings.
pub fn recovery_codes(user: &User) -> laravel::Result<Vec<String>> {
    match &user.two_factor_recovery_codes {
        Some(stored) => Ok(serde_json::from_str(&decrypt_serialized(stored)?)?),
        None => Ok(Vec::new()),
    }
}

/// The user's recovery code matching `given`, each compared in constant time as PHP's
/// `hash_equals` does: `TwoFactorLoginRequest::validRecoveryCode()`.
///
/// # Errors
///
/// Fails when the stored codes don't decrypt.
pub fn valid_recovery_code(user: &User, given: Option<&str>) -> laravel::Result<Option<String>> {
    let Some(given) = present(given) else {
        return Ok(None);
    };

    Ok(recovery_codes(user)?
        .into_iter()
        .find(|code| bool::from(code.as_bytes().ct_eq(given.as_bytes()))))
}

/// Swaps a used recovery code for a new one: `replaceRecoveryCode()`, which replaces the code in the
/// decrypted JSON as a string. That is safe because the codes are random strings of 21 characters,
/// none of them inside another, nor inside the JSON's punctuation.
///
/// # Errors
///
/// Fails when the user has no recovery codes, they don't decrypt or the user can't be saved.
pub async fn replace_recovery_code(user: &mut User, code: &str) -> laravel::Result<()> {
    let stored = user
        .two_factor_recovery_codes
        .as_deref()
        .ok_or_else(|| laravel::Error::msg("the user has no recovery codes to replace"))?;
    let replaced = decrypt_serialized(stored)?.replace(code, &totp::generate_recovery_code()?);
    update!(user {
        two_factor_recovery_codes: Some(encrypt_serialized(&replaced)?),
    })
    .await?;

    RecoveryCodeReplaced {
        user: user.clone(),
        code: code.to_owned(),
    }
    .dispatch()
    .await
}

/// The user's secret, decrypted, when they have one.
///
/// # Errors
///
/// Fails when the stored secret doesn't decrypt.
pub fn secret(user: &User) -> laravel::Result<Option<String>> {
    user.two_factor_secret.as_deref().map(decrypt_serialized).transpose()
}

/// The `otpauth://` URL of the user's secret, with the app's name as the issuer:
/// `twoFactorQrCodeUrl()`.
///
/// # Errors
///
/// Fails when the stored secret doesn't decrypt.
pub async fn qr_code_url(user: &User) -> laravel::Result<Option<String>> {
    let Some(secret) = secret(user)? else {
        return Ok(None);
    };
    let app_name: String = parity::config("app.name", || laravel::config().app.name.clone()).await?;

    Ok(Some(totp::qr_code_url(&app_name, &user.email, &secret)))
}

fn new_recovery_codes() -> laravel::Result<String> {
    let codes = (0..RECOVERY_CODES)
        .map(|_| totp::generate_recovery_code())
        .collect::<laravel::Result<Vec<_>>>()?;

    Ok(serde_json::to_string(&codes)?)
}

/// The string, unless PHP's `empty()` would call it empty: missing, `""` or `"0"`. Fortify tests
/// the secret and the codes it is given that way.
fn present(value: Option<&str>) -> Option<&str> {
    value.filter(|value| !value.is_empty() && *value != "0")
}
