//! Whether an account shows on the dashboard.

use laravel::model::update;
use laravel::prelude::*;
use laravel::validation::{ValidRequest, ValidatesRequest};

use super::owns_routed_account;
use crate::http::redirects::back;
use crate::models::Account;

/// Only the account's owner may hide it.
#[laravel::input]
pub struct UpdateVisibility {
    #[validate(required, invalid = "The hidden field must be true or false.")]
    hidden: bool,
}

impl ValidatesRequest for UpdateVisibility {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        owns_routed_account(request).await
    }
}

pub async fn update(mut account: Account, input: ValidRequest<UpdateVisibility>) -> laravel::Result<Redirect> {
    let (form, request) = input.into_parts();
    update!(account {
        hidden_on_dashboard: form.hidden
    })
    .await?;

    Ok(back(&request))
}
