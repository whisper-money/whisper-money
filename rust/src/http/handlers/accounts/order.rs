//! The order of the accounts on the accounts page.

use std::collections::HashSet;

use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::validation::{InvalidInput, ValidRequest};

use crate::http::redirects::back;
use crate::models::concerns::SoftDeletes;
use crate::models::{Account, User};

/// The ids must name accounts of the user, which [`update`] checks.
#[laravel::input]
#[validate(authenticated)]
pub struct ReorderAccounts {
    #[validate(required)]
    ids: Vec<String>,
}

/// Gives each account the position of its id in the list.
pub async fn update(
    Authenticated(user): Authenticated<User>,
    input: ValidRequest<ReorderAccounts>,
) -> laravel::Result<Redirect> {
    let (form, request) = input.into_parts();
    let owned: HashSet<Uuid> = Account::query()
        .filter(Account::user_id.eq(user.id))
        .pluck(Account::id)
        .await?
        .into_iter()
        .collect();

    // Any of the user's accounts will do, deleted ones included.
    let mut errors = InvalidInput::new();
    let mut ids = Vec::with_capacity(form.ids.len());
    for (index, id) in form.ids.iter().enumerate() {
        match id.parse::<Uuid>() {
            Ok(id) if owned.contains(&id) => ids.push(id),
            _ => {
                errors.add(format!("ids.{index}"), format!("The selected ids.{index} is invalid."));
            }
        }
    }
    if !errors.is_empty() {
        return Err(errors.into());
    }

    // One update per account: fine for the handful of accounts a user has.
    for (position, id) in ids.into_iter().enumerate() {
        Account::query()
            .filter(Account::id.eq(id) & Account::user_id.eq(user.id) & Account::not_deleted())
            .update()
            .position(u32::try_from(position)?)
            .await?;
    }

    Ok(back(&request))
}
