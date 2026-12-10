//! The order of the accounts on the accounts page (`AccountController::reorder`).

use laravel::prelude::*;
use laravel::validation::{InvalidInput, ValidRequest};

use crate::http::redirects::back;
use crate::models::{Account, User};

/// `ReorderAccountsRequest`. The ids must name accounts of the user, which [`update`] checks.
// @parity form-request:App\Http\Requests\ReorderAccountsRequest
#[laravel::input]
#[validate(authenticated)]
pub struct ReorderAccounts {
    #[validate(required)]
    ids: Vec<String>,
}

/// Gives each account the position of its id in the list.
// @parity route:PATCH /accounts/reorder
pub async fn update(
    Authenticated(user): Authenticated<User>,
    input: ValidRequest<ReorderAccounts>,
) -> laravel::Result<Redirect> {
    let (form, request) = input.into_parts();
    let owned: Vec<String> = Account::query()
        .filter(Account::user_id.eq(user.id))
        .pluck(Account::id)
        .await?
        .into_iter()
        .map(|id| id.to_string())
        .collect();

    // `Rule::exists` scoped to the user, deleted accounts included as PHP's rule counts them.
    let mut errors = InvalidInput::new();
    for (index, id) in form.ids.iter().enumerate() {
        if !owned.contains(id) {
            errors.add(format!("ids.{index}"), format!("The selected ids.{index} is invalid."));
        }
    }
    if !errors.is_empty() {
        return Err(errors.into());
    }

    // One update per account: fine for the handful of accounts a user has.
    for (position, id) in form.ids.iter().enumerate() {
        Account::query()
            .filter(Account::id.eq(id.parse::<laravel::str::Uuid>()?) & Account::user_id.eq(user.id))
            .update()
            .position(u32::try_from(position)?)
            .await?;
    }

    Ok(back(&request))
}
