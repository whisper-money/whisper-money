//! Whether an account shows on the dashboard (`AccountController::updateVisibility`).

use laravel::model::update;
use laravel::prelude::*;
use laravel::validation::{ValidRequest, ValidatesRequest};

use crate::http::redirects::back;
use crate::models::Account;

/// `UpdateAccountVisibilityRequest`: only the account's owner may hide it.
// @parity form-request:App\Http\Requests\UpdateAccountVisibilityRequest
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

/// Whether the signed-in user owns the account the route names.
pub(super) async fn owns_routed_account(request: &Request) -> laravel::Result<bool> {
    let account: Account = request.model("account").await?;
    let user: Option<crate::models::User> = request.user().await?;

    Ok(user.is_some_and(|user| user.id == account.user_id))
}

// @parity route:PATCH /accounts/{account}/visibility
pub async fn update(mut account: Account, input: ValidRequest<UpdateVisibility>) -> laravel::Result<Redirect> {
    let (form, request) = input.into_parts();
    update!(account {
        hidden_on_dashboard: form.hidden
    })
    .await?;

    Ok(back(&request))
}
