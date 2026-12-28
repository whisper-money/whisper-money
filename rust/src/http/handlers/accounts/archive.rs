//! Archiving an account and bringing it back.

use laravel::prelude::*;
use laravel::validation::{ValidRequest, ValidatesRequest};

use super::owns_routed_account;
use crate::actions::archive_account;
use crate::http::redirects::back;
use crate::models::Account;

/// Only the account's owner may archive it.
#[laravel::input]
pub struct ArchiveAccount {
    #[validate(required, invalid = "The archived field must be true or false.")]
    archived: bool,
}

impl ValidatesRequest for ArchiveAccount {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        owns_routed_account(request).await
    }
}

pub async fn update(mut account: Account, input: ValidRequest<ArchiveAccount>) -> laravel::Result<Redirect> {
    let (form, request) = input.into_parts();
    archive_account::set_archived(&mut account, form.archived).await?;

    Ok(back(&request))
}
