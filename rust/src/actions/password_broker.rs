//! Laravel's password broker as Fortify uses it (`Password::broker('users')`), over its
//! `DatabaseTokenRepository`: one reset token per address in `password_reset_tokens`, stored as a
//! bcrypt hash of the token the link carries, so a link either app sent works in the other.
//!
//! PHP's broker runs inside a `Timebox`, which the handlers put around these
//! ([`crate::support::timebox`]). It answers whether the address has an account anyway
//! ([`Status::InvalidUser`]).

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
    /// What `trans($status)` says about it, in `language`.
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
/// less than `auth.passwords.users.throttle` seconds ago: `PasswordBroker::sendResetLink()`.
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

    // The PHP model's `routeNotificationForMail` leaves out an address that bounced...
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
/// expired: `PasswordBroker::validateReset()`.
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
/// the token: `ResetUserPassword`, Fortify's `CompletePasswordReset` and the end of
/// `PasswordBroker::reset()`.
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

/// The user with that address, the way `EloquentUserProvider::retrieveByCredentials()` finds them.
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

/// Replaces the user's token with a new one, and returns it in the clear for the link:
/// `DatabaseTokenRepository::create()`. PHP's tokens are the hex of an HMAC of random bytes; these
/// are 64 random letters and digits, which the bcrypt hash and the link carry the same way.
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
