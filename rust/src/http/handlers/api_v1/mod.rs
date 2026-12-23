//! The public API's handlers, `App\Http\Controllers\Api\V1`, with the resources they answer with
//! (`App\Http\Resources\V1`) and the shared lookups of the base `Api\V1\Controller`.

pub mod account_input;
pub mod accounts;
pub mod achievements;
pub mod analytics;
pub mod automation_rule_applications;
pub mod automation_rules;
pub mod balances;
pub mod budgets;
pub mod categories;
pub mod cursor;
pub mod input;
pub mod labels;
pub mod open_api;
pub mod savings_goals;
pub mod spaces;
#[cfg(feature = "test-hooks")]
pub mod test_routes;
pub mod transaction_aggregates;
pub mod transaction_labels;
pub mod transaction_splits;
pub mod transactions;

use laravel::db::{Builder, col};
use laravel::model::Model;
use laravel::prelude::*;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use self::input::ApiInput;
use crate::models::concerns::{BelongsToSpace, SoftDeletes};
use crate::models::{Account, Category, Label, Space, User};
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
    find_owned(query, user, space, id).await?.or_abort(404)
}

/// The caller's own live row with this id in the space, if there is one.
///
/// # Errors
///
/// Fails when the row can't be read.
pub(crate) async fn find_owned<M>(query: Builder<M>, user: &User, space: &Space, id: &str) -> laravel::Result<Option<M>>
where
    M: Model + BelongsToSpace + SoftDeletes,
{
    let Some(id) = laravel_uuid(id) else {
        return Ok(None);
    };

    query
        .filter(owned_in_space::<M>(user, space) & M::not_deleted() & col("id").eq(id))
        .first()
        .await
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

/// The kinds of row a field may name that `ChecksIdsInSpace` looks up in the request's space.
#[derive(Clone, Copy)]
pub enum Owned {
    Accounts,
    Categories,
    Labels,
}

impl Owned {
    /// How the refusal names one: "is not {noun} of yours in this space".
    #[must_use]
    pub const fn noun(self) -> &'static str {
        match self {
            Self::Accounts => "an account",
            Self::Categories => "a category",
            Self::Labels => "a label",
        }
    }

    /// One and several of them, as an MCP tool's refusal and the tool that lists them say it.
    #[must_use]
    pub const fn names(self) -> (&'static str, &'static str) {
        match self {
            Self::Accounts => ("account", "accounts"),
            Self::Categories => ("category", "categories"),
            Self::Labels => ("label", "labels"),
        }
    }

    /// `ChecksIdsInSpace::idsFoundInSpace`: which of the ids sent in `value` (the items of a list
    /// field too) name the caller's own live rows of this kind in the space, lowercased. One query
    /// for them all.
    ///
    /// # Errors
    ///
    /// Fails when the rows can't be read.
    pub async fn found(self, user: &User, space: &Space, value: Option<&Value>) -> laravel::Result<Vec<String>> {
        let sent = sent_ids(value);
        if sent.is_empty() {
            return Ok(Vec::new());
        }

        let found = match self {
            Self::Accounts => owned_ids(Account::query(), Account::id, user, space, sent).await?,
            Self::Categories => owned_ids(Category::query(), Category::id, user, space, sent).await?,
            Self::Labels => owned_ids(Label::query(), Label::id, user, space, sent).await?,
        };

        Ok(found.iter().map(|id| id.to_string().to_lowercase()).collect())
    }

    /// `Rule::exists($table)->where('user_id', …)`: which of the ids sent in `value` (the items of
    /// a list field too) name a row of the caller's of this kind, in any space and deleted ones
    /// included, lowercased. One query for them all.
    ///
    /// # Errors
    ///
    /// Fails when the rows can't be read.
    pub async fn found_of_user(self, user: &User, value: Option<&Value>) -> laravel::Result<Vec<String>> {
        let sent = sent_ids(value);
        if sent.is_empty() {
            return Ok(Vec::new());
        }

        let found = match self {
            Self::Accounts => {
                Account::query()
                    .filter(Account::user_id.eq(user.id) & Account::id.is_in(sent))
                    .pluck(Account::id)
                    .await?
            }
            Self::Categories => {
                Category::query()
                    .filter(Category::user_id.eq(user.id) & Category::id.is_in(sent))
                    .pluck(Category::id)
                    .await?
            }
            Self::Labels => {
                Label::query()
                    .filter(Label::user_id.eq(user.id) & Label::id.is_in(sent))
                    .pluck(Label::id)
                    .await?
            }
        };

        Ok(found.iter().map(|id| id.to_string().to_lowercase()).collect())
    }
}

async fn owned_ids<M>(
    query: Builder<M>,
    id: laravel::model::Column<M, laravel::str::Uuid>,
    user: &User,
    space: &Space,
    sent: Vec<laravel::str::Uuid>,
) -> laravel::Result<Vec<laravel::str::Uuid>>
where
    M: Model + BelongsToSpace + SoftDeletes,
{
    query
        .filter(owned_in_space::<M>(user, space) & M::not_deleted() & id.is_in(sent))
        .pluck(id)
        .await
}

/// A field's value, or each item when it holds a list.
pub(crate) fn id_values(value: Option<&Value>) -> Vec<&Value> {
    match value {
        Some(Value::Array(items)) => items.iter().collect(),
        Some(Value::Object(items)) => items.values().collect(),
        Some(value) => vec![value],
        None => Vec::new(),
    }
}

/// The space, resolved before validating when a field sends an id to look up there, as
/// `ChecksIdsInSpace` resolves it inside its rule: a bad `space` then answers alone.
pub async fn space_for_lookups(
    lookups: &[(&str, Owned); 3],
    user: &mut User,
    input: &ApiInput,
) -> laravel::Result<Option<Space>> {
    if lookups.iter().all(|(field, _)| sent_ids(input.get(field)).is_empty()) {
        return Ok(None);
    }

    Ok(Some(space_of(user, input).await?))
}

/// Per field of `lookups`, the ids sent that name the caller's own rows in the space: none
/// when nothing needed the space.
pub async fn found_in_space(
    lookups: &[(&str, Owned); 3],
    user: &User,
    space: Option<&Space>,
    input: &ApiInput,
) -> laravel::Result<[Vec<String>; 3]> {
    let mut found: [Vec<String>; 3] = Default::default();
    if let Some(space) = space {
        for (index, (field, owned)) in lookups.iter().enumerate() {
            found[index] = owned.found(user, space, input.get(field)).await?;
        }
    }

    Ok(found)
}

/// The ids among a field's value (or items) that are UUIDs, as `Str::isUuid` reads them.
#[must_use]
pub fn sent_ids(value: Option<&Value>) -> Vec<laravel::str::Uuid> {
    id_values(value)
        .into_iter()
        .filter_map(|value| value.as_str().and_then(laravel_uuid))
        .collect()
}

/// `ChecksIdsInSpace::inSpace`: the field's value must be one of `found`.
pub fn in_space<'a>(found: &'a [String], noun: &'a str) -> impl Fn(&Value) -> Option<String> + 'a {
    found_among(found, move || {
        format!("The :attribute is not {noun} of yours in this space.")
    })
}

/// A lookup rule: the field's value must be one of `found` (lowercased ids), or fails with
/// `message`.
pub fn found_among<'a>(
    found: &'a [String],
    message: impl Fn() -> String + 'a,
) -> impl Fn(&Value) -> Option<String> + 'a {
    move |value| {
        let fits = value.as_str().is_some_and(|id| found.contains(&id.to_lowercase()));
        (!fits).then(&message)
    }
}
