//! Archiving an account and bringing it back (`AccountController::updateArchived`).

use laravel::prelude::*;
use laravel::validation::{ValidRequest, ValidatesRequest};

use super::owns_routed_account;
use crate::actions::archive_account;
use crate::http::redirects::back;
use crate::models::Account;

/// `ArchiveAccountRequest`: only the account's owner may archive it.
// @parity form-request:App\Http\Requests\ArchiveAccountRequest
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

// @parity route:PATCH /accounts/{account}/archived
pub async fn update(mut account: Account, input: ValidRequest<ArchiveAccount>) -> laravel::Result<Redirect> {
    let (form, request) = input.into_parts();
    archive_account::set_archived(&mut account, form.archived).await?;

    Ok(back(&request))
}
