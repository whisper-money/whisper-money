//! The notifications the PHP app sends, each with the PHP class it ports, their mail in Laravel's
//! markdown layout ([`crate::mail::markdown`]).

use laravel::mail::Message;
use laravel::notification;
use laravel::prelude::*;
use laravel::time::ToSpan;
use serde::Serialize;
use sha1::{Digest, Sha1};

use crate::config::passwords::Passwords;
use crate::http::handlers::auth::{email_verification, new_password};
use crate::locale::Translations;
use crate::mail::views;
use crate::models::User;
use crate::parity::PortOf;

/// The link to the form that resets a forgotten password: Laravel's
/// `Illuminate\Auth\Notifications\ResetPassword`, which the PHP app sends as it is.
#[derive(Clone, Debug, Serialize)]
pub struct ResetPassword {
    pub token: String,
    #[serde(skip)]
    pub expiry_minutes: i64,
}

#[notification]
impl ResetPassword {
    fn mail(&self, user: &User) -> laravel::Result<Message> {
        let url = route!(new_password::create, token = &self.token, email = &user.email)?;
        let lines = Translations::of(user.preferred_locale());
        let message = Message::new().subject(lines.get("Reset your password"));

        Ok(views::reset_password(&lines, &url, self.expiry_minutes).into_message(message, &lines))
    }
}

impl PortOf for ResetPassword {
    const PHP_CLASS: &'static str = "Illuminate\\Auth\\Notifications\\ResetPassword";
}

/// The link that verifies a new user's email address, signed and good for
/// `auth.verification.expire` minutes. It opens the public route, so it works in a browser the user
/// isn't signed in on: `App\Notifications\VerifyEmailNotification`.
#[derive(Clone, Debug, Serialize)]
pub struct VerifyEmailNotification {
    #[serde(skip)]
    pub url: String,
}

impl VerifyEmailNotification {
    /// The notification for `user`, with its link signed now.
    ///
    /// # Errors
    ///
    /// Fails when the settings can't be read or the link can't be signed (no `APP_KEY`).
    pub async fn for_user(user: &User) -> laravel::Result<Self> {
        let minutes = Passwords::current().await?.verification_expiry_minutes;
        let url = laravel::url::temporary_signed_route(
            email_verification::verify_public,
            minutes.minutes(),
            [("id", user.id.to_string()), ("hash", email_hash(&user.email))],
        )?;

        Ok(Self { url })
    }

    /// Emails `user` a link that verifies their address, unless mail can't reach them:
    /// `User::sendEmailVerificationNotification()`.
    ///
    /// # Errors
    ///
    /// Fails when the link can't be signed or the email can't be sent.
    pub async fn send_to(user: &User) -> laravel::Result<()> {
        if !user.can_receive_emails().await? {
            return Ok(());
        }

        notification::to(user).send(Self::for_user(user).await?).await
    }
}

// @parity notification:App\Notifications\VerifyEmailNotification
#[notification]
impl VerifyEmailNotification {
    fn mail(&self, user: &User) -> Message {
        let lines = Translations::of(user.preferred_locale());
        let message = Message::new().subject(lines.get("Verify Your Email - Whisper Money"));

        views::verify_email(&lines, &user.name, &self.url).into_message(message, &lines)
    }
}

impl PortOf for VerifyEmailNotification {
    const PHP_CLASS: &'static str = "App\\Notifications\\VerifyEmailNotification";
}

/// The `{hash}` of a verification link: `sha1($user->getEmailForVerification())`, in hex.
pub fn email_hash(email: &str) -> String {
    hex::encode(Sha1::digest(email.as_bytes()))
}
