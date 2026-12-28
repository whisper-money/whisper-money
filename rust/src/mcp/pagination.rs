//! laravel/mcp's `CursorPaginator`: a cursor is the offset the next page starts at.

use base64::Engine as _;
use serde_json::{Map, Value, json};

use super::message::{Call, INTERNAL_ERROR, RpcError};
use super::{header_value, message, validate};
use crate::http::handlers::api_v1::input::Rule;
use crate::support::loose_casts;

const PER_PAGE: usize = 15;
const MOST_PER_PAGE: usize = 50;

/// The page of `items` the call asks for, under `key`.
pub fn page(call: &Call, key: &str, items: Vec<Value>) -> Result<Value, RpcError> {
    let asked = call.params.get("per_page");
    let is_blank = asked.and_then(Value::as_str).is_some_and(|text| text.trim().is_empty());
    validate(call, |validator| {
        validator.field("cursor", &[Rule::Nullable, Rule::String]).field_when(
            !is_blank,
            "per_page",
            &[Rule::Nullable, Rule::StrictInteger, Rule::Min(1)],
        );
    })?;
    let per_page = match asked {
        None | Some(Value::Null) => PER_PAGE,
        // Laravel validates no blank text, and laravel/mcp then fails on it.
        Some(asked) => asked
            .as_u64()
            .map(|asked| usize::try_from(asked).unwrap_or(MOST_PER_PAGE).min(MOST_PER_PAGE))
            .ok_or_else(|| call.error(INTERNAL_ERROR, "Something went wrong while processing the request."))?,
    };
    let start = call.params.get("cursor").and_then(Value::as_str).map_or(0, offset);
    let end = start.saturating_add(per_page);
    let has_more = items.len() > end;

    let mut page = Map::new();
    page.insert(key.to_owned(), items.into_iter().skip(start).take(per_page).collect());
    if has_more {
        let cursor = base64::engine::general_purpose::STANDARD.encode(json!({ "offset": end }).to_string());
        page.insert("nextCursor".to_owned(), json!(cursor));
    }

    Ok(Value::Object(page))
}

/// The offset a cursor holds; one that can't be read starts over.
fn offset(cursor: &str) -> usize {
    header_value::LENIENT_BASE64
        .decode(cursor)
        .ok()
        .and_then(|decoded| message::decode(&decoded))
        .and_then(|cursor| cursor.get("offset").map(loose_casts::int))
        .and_then(|offset| usize::try_from(offset).ok())
        .unwrap_or_default()
}
