//! The space an MCP tool or `/api/v1` request operates on: `App\Services\SpaceResolver`.
//!
//! Permissions mirror the web app, which only ever shows a user their own rows: membership of a
//! shared space (`accessible_spaces`) picks the space, and every row read, written or referenced
//! inside it must also be the caller's (`user_id`). Look rows up through [`owned_in_space`], never
//! with a bare `for_space`: `ownedInSpaceOrFail` is `M::query().filter(owned_in_space::<M>(..) &
//! M::not_deleted()).find_or_fail(id)`.
//!
//! PHP reads the `space` argument off the request itself (`forApiRequest`); here the handler
//! passes the value it read from its validated input, query or body.

use laravel::db::Condition;
use laravel::validation::invalid;

use crate::models::concerns::BelongsToSpace;
use crate::models::{Space, User};

/// Where the `/api/v1` failure message sends the caller for the valid ids.
pub const API_HINT: &str = "List the valid ids with GET /api/v1/spaces.";

/// The space with this id among the ones the user can access, or their personal space when the id
/// is empty. An id the user can't reach is a validation error on `space`, ending with `hint`.
///
/// # Errors
///
/// Fails with a `space` validation error for an inaccessible id, or when the spaces can't be read.
pub async fn resolve(user: &mut User, space_id: &str, hint: &str) -> laravel::Result<Space> {
    if space_id.is_empty() {
        let personal = Space::first_where(Space::owner_id.eq(user.id) & Space::personal.eq(true)).await?;

        return match personal {
            Some(space) => Ok(space),
            None => user.active_space().await,
        };
    }

    let space = user
        .accessible_spaces()
        .await?
        .into_iter()
        .find(|space| space.id.to_string() == space_id);

    match space {
        Some(space) => Ok(space),
        None => invalid!(space => format!("You do not have access to a space with id {space_id}. {hint}")),
    }
}

/// The space a `/api/v1` request operates on, from its optional `space` input.
///
/// # Errors
///
/// As [`resolve`].
pub async fn for_api_request(user: &mut User, space: Option<&str>) -> laravel::Result<Space> {
    resolve(user, space.unwrap_or_default(), API_HINT).await
}

/// Narrows a query to the caller's own rows in `space`. Another member's row is left out like one
/// that does not exist, so a `find_or_fail` on it is a 404.
#[must_use]
pub fn owned_in_space<M: BelongsToSpace>(user: &User, space: &Space) -> Condition {
    M::SPACE_ID.eq(space.id) & M::USER_ID.eq(user.id)
}
