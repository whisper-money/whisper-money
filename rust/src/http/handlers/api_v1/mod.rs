//! The public API's handlers, `App\Http\Controllers\Api\V1`, with the resources they answer with
//! (`App\Http\Resources\V1`) and the shared lookups of the base `Api\V1\Controller`.

pub mod account_input;
pub mod accounts;
pub mod balances;
pub mod categories;
pub mod cursor;
pub mod input;
pub mod labels;
pub mod spaces;
#[cfg(feature = "test-hooks")]
pub mod test_routes;
pub mod transactions;

use laravel::db::{Builder, col};
use laravel::model::Model;
use laravel::prelude::*;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use self::input::ApiInput;
use crate::models::concerns::{BelongsToSpace, SoftDeletes};
use crate::models::{Space, User};
use crate::rules::laravel_uuid;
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
    let Some(id) = laravel_uuid(id) else {
        laravel::abort!(404);
    };

    query
        .filter(owned_in_space::<M>(user, space) & M::not_deleted() & col("id").eq(id))
        .first()
        .await?
        .or_abort(404)
}

/// The strings a list of enum cases is stored and shown as, for `Rule::in`.
#[must_use]
pub fn enum_values<T: Serialize + Copy>(cases: &[T]) -> Vec<String> {
    cases.iter().map(|&case| enum_value(case)).collect()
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

/// `ChecksIdsInSpace::idsFoundInSpace`: which of the ids sent in `values` (the items of a list
/// field too) name the caller's own live rows in the space, lowercased. One query for them all.
///
/// # Errors
///
/// Fails when the rows can't be read.
pub async fn ids_in_space<M>(
    query: Builder<M>,
    id: laravel::model::Column<M, laravel::str::Uuid>,
    user: &User,
    space: &Space,
    values: &[&Value],
) -> laravel::Result<Vec<String>>
where
    M: Model + BelongsToSpace + SoftDeletes,
{
    let sent: Vec<laravel::str::Uuid> = values
        .iter()
        .flat_map(|value| match value {
            Value::Array(items) => items.iter().collect::<Vec<_>>(),
            Value::Object(items) => items.values().collect(),
            other => vec![*other],
        })
        .filter_map(|value| value.as_str().and_then(laravel_uuid))
        .collect();
    if sent.is_empty() {
        return Ok(Vec::new());
    }

    let found: Vec<laravel::str::Uuid> = query
        .filter(owned_in_space::<M>(user, space) & M::not_deleted() & id.is_in(sent))
        .pluck(id)
        .await?;

    Ok(found.iter().map(|id| id.to_string().to_lowercase()).collect())
}

/// Whether a field sends an id `ChecksIdsInSpace` looks up: one that needs the space resolved.
#[must_use]
pub fn sends_ids(value: Option<&Value>) -> bool {
    let is_id = |value: &Value| value.as_str().and_then(laravel_uuid).is_some();
    match value {
        Some(Value::Array(items)) => items.iter().any(is_id),
        Some(Value::Object(items)) => items.values().any(is_id),
        Some(value) => is_id(value),
        None => false,
    }
}

/// `ChecksIdsInSpace::inSpace`: the field's value must be one of `found`.
pub fn in_space<'a>(found: &'a [String], noun: &'a str) -> impl Fn(&Value) -> Option<String> + 'a {
    move |value| {
        let fits = value.as_str().is_some_and(|id| found.contains(&id.to_lowercase()));
        (!fits).then(|| format!("The :attribute is not {noun} of yours in this space."))
    }
}
