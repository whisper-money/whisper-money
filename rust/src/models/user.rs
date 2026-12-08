use laravel::auth::{Authenticatable, RememberToken};
use laravel::hash::PasswordHash;
use laravel::mail::Address;
use laravel::model::model;
use laravel::notification::ReceivesMail;
use laravel::str::Uuid;

/// A row of the PHP app's `users` table, with only the columns the session guard needs.
#[model]
#[derive(Authenticatable)]
pub struct User {
    pub id: Uuid,
    pub email: String,
    #[serde(skip)]
    pub password: PasswordHash,
    #[serde(skip)]
    pub remember_token: Option<RememberToken>,
}

impl ReceivesMail for User {
    fn mail_address(&self) -> Option<Address> {
        Some(Address::new(&self.email))
    }
}
