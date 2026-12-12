//! `App\Http\ApiV1\CursorPaginator` and `Listing`: Stripe-style cursor pagination shared by every
//! `/api/v1` list endpoint.
//!
//! Query parameters: `limit` (1–100, default 25) and either `starting_after` or `ending_before`,
//! the id of an object from a previous page. The page answers `{"data": [...], "has_more": bool}`,
//! `has_more` saying whether more objects lie past the page in the direction being walked.
//!
//! The order ends on the primary key, so ties on the leading sort keys keep a stable order. The
//! cursor is looked up within the caller's scoped query: an id that doesn't exist there is a
//! `400`. Rows past the cursor are compared against its own columns through scalar subqueries, so
//! no sort value ever leaves the database.

use laravel::db::{self, Builder, Condition, col};
use laravel::model::Model;
use laravel::prelude::*;
use laravel::str::Uuid;
use serde_json::{Value, json};

use super::input::{ApiInput, Rule, Validator, int_value, is_empty};
use crate::http::api_v1::ApiV1Error;

const DEFAULT_LIMIT: i64 = 25;
const MAX_LIMIT: i64 = 100;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Asc,
    Desc,
}

impl Direction {
    const fn reversed(self) -> Self {
        match self {
            Self::Asc => Self::Desc,
            Self::Desc => Self::Asc,
        }
    }
}

/// An order of a list, ending on the primary key.
pub type Order = &'static [(&'static str, Direction)];

/// `Listing::NewestFirst`: the order of most lists.
pub const NEWEST_FIRST: Order = &[("created_at", Direction::Desc), ("id", Direction::Desc)];

/// One page of `query` (already scoped to what the caller may see), in `order`, each row shown
/// with `resource`.
///
/// # Errors
///
/// Fails as [`page`] does.
pub async fn paginate<M>(
    request: &Request,
    table: &'static str,
    query: Builder<M>,
    order: Order,
    resource: impl Fn(&M) -> Value,
) -> laravel::Result<Json<Value>>
where
    M: Model,
    Builder<M>: Clone,
{
    let (rows, has_more) = page(request, table, query, order).await?;

    Ok(answer(rows.iter().map(resource).collect(), has_more))
}

/// The page's answer: the rows shown, and whether more lie past them.
#[must_use]
pub fn answer(data: Vec<Value>, has_more: bool) -> Json<Value> {
    Json(json!({ "data": data, "has_more": has_more }))
}

/// The rows of one page of `query`, in `order`, and whether more lie past them, for a list whose
/// rows are shown with more than the row itself.
///
/// # Errors
///
/// Fails with a `422` for a bad `limit` or both cursors, a `400 invalid_cursor` for a cursor
/// outside the list, or when the rows can't be read.
pub async fn page<M>(
    request: &Request,
    table: &'static str,
    query: Builder<M>,
    order: Order,
) -> laravel::Result<(Vec<M>, bool)>
where
    M: Model,
    Builder<M>: Clone,
{
    assert_ends_on_primary_key(order);

    let params = Params::read(request)?;
    let backwards = params.ending_before.is_some();
    let direction: Vec<(&str, Direction)> = order
        .iter()
        .map(|&(column, direction)| (column, if backwards { direction.reversed() } else { direction }))
        .collect();

    let mut page = query.clone();
    if let Some(cursor) = params.starting_after.as_deref().or(params.ending_before.as_deref()) {
        let id = cursor_id(query, cursor).await?;
        page = page.filter(after(table, &direction, id));
    }
    for &(column, direction) in &direction {
        page = page.order_by(match direction {
            Direction::Asc => col(column).asc(),
            Direction::Desc => col(column).desc(),
        });
    }

    let mut rows = page
        .limit(u64::try_from(params.limit + 1).unwrap_or(u64::MAX))
        .get()
        .await?;
    let limit = usize::try_from(params.limit).unwrap_or(usize::MAX);
    let has_more = rows.len() > limit;
    rows.truncate(limit);
    if backwards {
        rows.reverse();
    }

    Ok((rows, has_more))
}

/// Ties on the leading sort keys need the primary key last to keep a stable order.
fn assert_ends_on_primary_key(order: Order) {
    assert!(
        order.last().is_some_and(|(column, _)| *column == "id"),
        "Cursor pagination must be ordered by the primary key last."
    );
}

struct Params {
    limit: i64,
    starting_after: Option<String>,
    ending_before: Option<String>,
}

impl Params {
    /// The query string alone, validated as `CursorPaginator::paginate` validates it.
    fn read(request: &Request) -> laravel::Result<Self> {
        let query = ApiInput::query(request);
        let prohibits = |value: &Value| {
            let ending_before = query.get("ending_before").is_some_and(|other| !is_empty(other));
            (!is_empty(value) && ending_before)
                .then(|| "The :attribute field prohibits ending before from being present.".to_owned())
        };

        Validator::new(&query)
            .field(
                "limit",
                &[Rule::Sometimes, Rule::Integer, Rule::Min(1), Rule::Max(MAX_LIMIT)],
            )
            .field(
                "starting_after",
                &[Rule::Sometimes, Rule::String, Rule::Check(&prohibits)],
            )
            .field("ending_before", &[Rule::Sometimes, Rule::String])
            .finish()?;

        Ok(Self {
            limit: query.get("limit").map_or(DEFAULT_LIMIT, int_value),
            starting_after: query.text("starting_after").map(str::to_owned),
            ending_before: query.text("ending_before").map(str::to_owned),
        })
    }
}

/// The cursor's id, when it names a row of the scoped list.
async fn cursor_id<M>(query: Builder<M>, cursor: &str) -> laravel::Result<Uuid>
where
    M: Model,
{
    let id = crate::rules::laravel_uuid(cursor);
    if let Some(id) = id
        && query.filter(col("id").eq(id)).exists().await?
    {
        return Ok(id);
    }

    Err(ApiV1Error::new(
        StatusCode::BAD_REQUEST,
        "invalid_cursor",
        format!("No object with id {cursor} exists in this list."),
    )
    .into_error())
}

/// The rows that sort strictly after the cursor: `(a > x) or (a = x and (b > y or ...))`.
fn after(table: &'static str, order: &[(&'static str, Direction)], cursor: Uuid) -> Condition {
    let [(column, direction), rest @ ..] = order else {
        unreachable!("the order ends on the primary key");
    };
    let value = || db::table(table).select([*column]).filter(col("id").eq(cursor));
    let beyond = match direction {
        Direction::Asc => col(*column).gt(value()),
        Direction::Desc => col(*column).lt(value()),
    };

    if rest.is_empty() {
        return beyond;
    }

    beyond | (col(*column).eq(value()) & after(table, rest, cursor))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[should_panic(expected = "ordered by the primary key last")]
    fn requires_the_order_to_end_on_the_primary_key() {
        assert_ends_on_primary_key(&[("created_at", Direction::Desc)]);
    }

    #[test]
    fn accepts_an_order_ending_on_the_primary_key() {
        assert_ends_on_primary_key(NEWEST_FIRST);
    }
}
