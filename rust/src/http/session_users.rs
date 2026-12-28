//! The session guard's users, whose sessions outlive a password change.
//!
//! The framework ties every session and remember cookie to the user's password hash, so changing
//! the password signs the other devices out. In this app the sessions stay signed in. The guard is
//! given no hash to tie them to, so what checks a password reads [`User::password`] itself:
//! [`CurrentPassword`] and the sign-in (`handlers::auth::session`).
//!
//! Remember cookies do have to stop working, so whatever changes a password has to change the
//! `remember_token` with it.

use laravel::auth::{Authenticatable, RememberToken, UserProvider};
use laravel::container::singleton;
use laravel::db::{self, col, values};
use laravel::hash::{self, PasswordHash};
use laravel::model::update;
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::validation::{Field, Rule, RuleError, ValidationRule};

use crate::models::User;
use crate::models::concerns::SoftDeletes;

impl Authenticatable for User {
    type Id = Uuid;

    fn auth_id(&self) -> Uuid {
        self.id
    }

    /// None on purpose: see the module.
    fn auth_password(&self) -> Option<&PasswordHash> {
        None
    }

    fn remember_token(&self) -> Option<&str> {
        self.remember_token.as_ref().map(RememberToken::as_str)
    }
}

/// The users the session guard signs in, from the `users` table.
#[singleton]
pub struct SessionUsers;

impl UserProvider for SessionUsers {
    type User = User;

    async fn find(&self, id: &Uuid) -> laravel::Result<Option<User>> {
        User::first_where(User::id.eq(*id) & User::not_deleted()).await
    }

    async fn find_for_login(&self, email: &str) -> laravel::Result<Option<User>> {
        User::query()
            .filter(User::email.eq(email) & User::not_deleted())
            .first()
            .await
    }

    async fn update_password(&self, user: &User, password: &PasswordHash) -> laravel::Result<()> {
        let mut user = user.clone();
        update!(user {
            password: password.clone()
        })
        .await?;

        Ok(())
    }

    /// Leaves `updated_at` alone.
    async fn update_remember_token(&self, user: &User, token: &str) -> laravel::Result<()> {
        db::table("users")
            .filter(col("id").eq(user.id))
            .update(values! { remember_token: token })
            .await?;

        Ok(())
    }
}

/// The `current_password` rule. The framework's own asks the guard for the hash.
pub struct CurrentPassword(Option<PasswordHash>);

impl CurrentPassword {
    /// The rule for the request's user.
    ///
    /// # Errors
    ///
    /// Fails when the session guard can't load the user.
    pub async fn of(request: &Request) -> laravel::Result<Rule> {
        let user: Option<User> = request.user().await?;

        Ok(Rule::custom(Self(user.map(|user| user.password))))
    }
}

impl ValidationRule for CurrentPassword {
    async fn validate(&self, field: &Field<'_>) -> Result<(), RuleError> {
        if let (Some(hashed), Some(password)) = (&self.0, field.value.and_then(|value| value.as_str()))
            && hash::check(password, hashed).await
        {
            return Ok(());
        }

        Err(field.reject("The password is incorrect."))
    }
}
