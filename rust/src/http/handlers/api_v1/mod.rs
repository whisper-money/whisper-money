//! The public API's handlers, `App\Http\Controllers\Api\V1`, with the resources they answer with
//! (`App\Http\Resources\V1`) and the shared lookups of the base `Api\V1\Controller`.

pub mod categories;
pub mod cursor;
pub mod input;
pub mod labels;
pub mod spaces;
#[cfg(feature = "test-hooks")]
pub mod test_routes;

use laravel::db::{Builder, col};
use laravel::model::Model;
use laravel::prelude::*;
use laravel::str::Uuid;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use self::input::ApiInput;
use crate::models::concerns::{BelongsToSpace, SoftDeletes};
use crate::models::{Space, User};
use crate::space_resolver::{self, owned_in_space};

/// `Controller::space`: the space the request's `space` input names, or the personal one.
///
/// # Errors
///
/// Fails with a `space` validation error for a space the user can't reach.
pub async fn space_of(user: &mut User, input: &ApiInput) -> laravel::Result<Space> {
    space_resolver::for_api_request(user, Some(&input.space())).await
}

/// `SpaceResolver::ownedInSpaceOrFail`: the caller's own live row with this id in the space. Any
/// other is a `404`, like one that doesn't exist.
///
/// # Errors
///
/// Fails with a `404`, or when the row can't be read.
pub async fn owned<M>(query: Builder<M>, user: &User, space: &Space, id: &str) -> laravel::Result<M>
where
    M: Model + BelongsToSpace + SoftDeletes,
{
    let Some(id) = uuid_param(id) else {
        laravel::abort!(404);
    };

    query
        .filter(owned_in_space::<M>(user, space) & M::not_deleted() & col("id").eq(id))
        .first()
        .await?
        .or_abort(404)
}

/// `Str::isUuid`: a UUID in its hyphenated form, in either case. The routes' `whereUuid` and the
/// cursor accept nothing else.
#[must_use]
pub fn uuid_param(text: &str) -> Option<Uuid> {
    let bytes = text.as_bytes();
    let well_formed = bytes.len() == 36
        && bytes.iter().enumerate().all(|(index, byte)| match index {
            8 | 13 | 18 | 23 => *byte == b'-',
            _ => byte.is_ascii_hexdigit(),
        });

    well_formed.then(|| text.parse().ok()).flatten()
}

/// The string an enum is stored and shown as.
#[must_use]
pub fn enum_value<T: Serialize>(value: T) -> String {
    match serde_json::to_value(value) {
        Ok(Value::String(text)) => text,
        _ => String::new(),
    }
}

/// The enum case a validated string names.
#[must_use]
pub fn enum_from<T: DeserializeOwned>(text: &str) -> Option<T> {
    serde_json::from_value(Value::String(text.to_owned())).ok()
}
