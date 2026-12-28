//! Resetting a forgotten password: one reset token per address in `password_reset_tokens`, stored
//! as a bcrypt hash of the token the link carries.
//!
//! The handlers run these inside a timebox ([`crate::support::timebox`]), which hides how long they
//! take. The answer still says whether the address has an account ([`Status::InvalidUser`]).

use laravel::auth::RememberToken;
use laravel::db::{self, col, values};
use laravel::hash::{self, Password};
use laravel::model::update;
use laravel::notification;
use laravel::time::{Timestamp, ToSpan};

use crate::config::passwords::Passwords;
use crate::events::PasswordReset;
use crate::locale;
use crate::models::User;
use crate::models::concerns::SoftDeletes;
use crate::notifications::ResetPassword;

const TOKENS: &str = "password_reset_tokens";

/// What the broker did: `PasswordBroker`'s constants.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    ResetLinkSent,
    PasswordReset,
    InvalidUser,
    InvalidToken,
    ResetThrottled,
}

impl Status {
    /// The message for it, in `language`.
    pub fn message(self, language: &str) -> String {
        let key = match self {
            Self::ResetLinkSent => "sent",
            Self::PasswordReset => "reset",
            Self::InvalidUser => "user",
            Self::InvalidToken => "token",
            Self::ResetThrottled => "throttled",
        };

        locale::language_line(language, &format!("passwords.{key}"))
    }
}

/// Emails the user with that address a link to reset their password, unless the last one went out
/// less than `auth.passwords.users.throttle` seconds ago.
///
/// # Errors
///
/// Fails when the database can't be read or written, or the email can't be sent.
pub async fn send_reset_link(email: &str) -> laravel::Result<Status> {
    let Some(user) = find_user(email).await? else {
        return Ok(Status::InvalidUser);
    };
    let settings = Passwords::current().await?;

    if let Some((_, created_at)) = token_of(&user).await?
        && created_at + settings.reset_throttle_seconds.seconds() > laravel::now().timestamp()
    {
        return Ok(Status::ResetThrottled);
    }

    let token = create_token(&user).await?;

    // An address that bounced gets no email...
    if user.can_receive_emails().await? {
        notification::to(&user)
            .send(ResetPassword {
                token,
                expiry_minutes: settings.reset_expiry_minutes,
            })
            .await?;
    }

    Ok(Status::ResetLinkSent)
}

/// The user a reset form is for, when `token` is the one their last link carried and it hasn't
/// expired.
///
/// # Errors
///
/// Fails when the database can't be read.
pub async fn validate_reset(email: &str, token: &str) -> laravel::Result<Result<User, Status>> {
    let Some(user) = find_user(email).await? else {
        return Ok(Err(Status::InvalidUser));
    };
    let Some((hashed, created_at)) = token_of(&user).await? else {
        return Ok(Err(Status::InvalidToken));
    };
    let expiry = Passwords::current().await?.reset_expiry_minutes;

    if created_at + expiry.minutes() < laravel::now().timestamp() || !hash::check(token, &hashed).await {
        return Ok(Err(Status::InvalidToken));
    }

    Ok(Ok(user))
}

/// Stores the new password, cycles the remember token so other devices are signed out, and spends
/// the token.
///
/// # Errors
///
/// Fails when the database can't be written.
pub async fn reset(mut user: User, password: &Password) -> laravel::Result<Status> {
    // The password and the spent token change together, so a token never outlives the reset...
    let user = db::transaction(async |_| {
        update!(user {
            password: password,
            remember_token: Some(RememberToken(laravel::str::random(60))),
        })
        .await?;
        delete_tokens(&user).await?;

        Ok(user)
    })
    .await?;

    PasswordReset { user }.dispatch().await?;

    Ok(Status::PasswordReset)
}

/// The user with that address, unless their account is deleted.
async fn find_user(email: &str) -> laravel::Result<Option<User>> {
    User::query()
        .filter(User::email.eq(email) & User::not_deleted())
        .first()
        .await
}

/// The user's token row: the hashed token and when it was made.
async fn token_of(user: &User) -> laravel::Result<Option<(String, Timestamp)>> {
    let row: Option<(String, Option<Timestamp>)> = db::table(TOKENS)
        .select(["token", "created_at"])
        .filter(col("email").eq(&user.email))
        .first()
        .await?;

    Ok(row.and_then(|(token, created_at)| Some((token, created_at?))))
}

/// Replaces the user's token with a new one, and returns it in the clear for the link.
async fn create_token(user: &User) -> laravel::Result<String> {
    let token = laravel::str::random(64);
    let hashed = hash::make(&token).await?;

    db::transaction(async |_| {
        delete_tokens(user).await?;
        db::table(TOKENS)
            .insert(values! {
                email: &user.email,
                token: hashed,
                created_at: laravel::now().timestamp(),
            })
            .await?;

        Ok(())
    })
    .await?;

    Ok(token)
}

async fn delete_tokens(user: &User) -> laravel::Result<()> {
    db::table(TOKENS).filter(col("email").eq(&user.email)).delete().await?;

    Ok(())
}
