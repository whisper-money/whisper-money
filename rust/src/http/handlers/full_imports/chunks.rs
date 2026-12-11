//! Staging a full import's rows: one chunk of up to 500 movements or balances per request.

use laravel::prelude::*;
use serde_json::{Map, Value, json};

use super::authorize_draft;
use super::plan::{filled, kept};
use crate::currencies;
use crate::enums::ImportChunkKind;
use crate::http::handlers::translate;
use crate::models::{Import, ImportChunk, User};
use crate::rules::{RawInput, attribute, trimmed_input};

const MAX_ROWS: usize = 500;
const TRANSACTION_FIELDS: [&str; 8] = [
    "account_key",
    "date",
    "amount",
    "description",
    "notes",
    "category_key",
    "external_id",
    "currency_code",
];
const BALANCE_FIELDS: [&str; 3] = ["account_key", "date", "balance"];

/// Stores a chunk, keyed on its position: a chunk the browser re-sends after a dropped response
/// replaces itself instead of doubling up.
// @parity route:POST /api/full-imports/{import}/chunks
pub async fn store(
    Authenticated(user): Authenticated<User>,
    import: Import,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let body = trimmed_input(request.parse()?);
    let (kind, position, rows) = validate(&import, &body).await?;
    authorize_draft(&user, &import).await?;

    let row_count = u32::try_from(rows.len()).unwrap_or(u32::MAX);
    let existing = import
        .chunks()
        .filter(ImportChunk::kind.eq(kind) & ImportChunk::position.eq(position))
        .first()
        .await?;
    match existing {
        Some(mut chunk) => {
            chunk.update().rows(Value::Array(rows)).row_count(row_count).await?;
        }
        None => {
            ImportChunk::create()
                .import_id(import.id)
                .kind(kind)
                .position(position)
                .rows(Value::Array(rows))
                .row_count(row_count)
                .await?;
        }
    }

    // An upload still going is not an abandoned draft.
    let mut import = import;
    import.update().updated_at(Some(laravel::now().timestamp())).await?;

    Ok(Json(json!({ "received": import.staged_row_count(kind).await? })))
}

// @parity form-request:App\Http\Requests\Api\StoreFullImportChunkRequest
async fn validate(import: &Import, body: &Value) -> laravel::Result<(ImportChunkKind, u32, Vec<Value>)> {
    let mut input = RawInput::default();
    let kind = input.required("kind", body.get("kind")).and_then(|value| {
        let kind = value
            .as_str()
            .and_then(|text| ImportChunkKind::ALL.into_iter().find(|kind| kind.value() == text));
        if kind.is_none() {
            input.reject("kind", "The selected kind is invalid.");
        }
        kind
    });
    let position = input.integer("position", body.get("position")).and_then(|position| {
        let position = u32::try_from(position).ok();
        if position.is_none() {
            input.reject("position", "The position field must be at least 0.");
        }
        position
    });
    let rows = input.required("rows", body.get("rows")).and_then(|rows| {
        let rows: Vec<Map<String, Value>> = match rows {
            Value::Array(items) => items
                .iter()
                .map(|item| item.as_object().cloned().unwrap_or_default())
                .collect(),
            Value::Object(items) => items
                .values()
                .map(|item| item.as_object().cloned().unwrap_or_default())
                .collect(),
            _ => {
                input.reject("rows", "The rows field must be an array.");
                return None;
            }
        };
        input.max_items("rows", rows.len(), MAX_ROWS);
        Some(rows)
    });

    let transactions = body.get("kind").and_then(Value::as_str) == Some(ImportChunkKind::Transactions.value());
    let keys = (plan_keys(import, "accounts"), plan_keys(import, "categories"));
    let rows = rows.map(|rows| {
        rows.into_iter()
            .enumerate()
            .map(|(index, row)| validate_row(&mut input, &keys, index, row, transactions))
            .collect::<Vec<_>>()
    });

    if input.is_valid()
        && let (Some(kind), Some(position), Some(rows)) = (kind, position, &rows)
    {
        check_room(&mut input, import, kind, position, rows.len()).await?;
    }

    let checked = (|| Some((kind?, position?, rows?)))();

    Ok(input.validated(checked)?)
}

/// The rules on one row, after `prepareForValidation` upper-cased and trimmed its currency. Gives
/// back the keys a rule names.
fn validate_row(
    input: &mut RawInput,
    (account_keys, category_keys): &(Vec<String>, Vec<String>),
    index: usize,
    mut row: Map<String, Value>,
    transactions: bool,
) -> Value {
    let path = |field: &str| format!("rows.{index}.{field}");
    if let Some(Value::String(code)) = row.get_mut("currency_code") {
        *code = code.trim().to_uppercase();
    }

    if let Some(key) = input.required(&path("account_key"), row.get("account_key"))
        && let Some(key) = input.text(&path("account_key"), key, usize::MAX)
        && !account_keys.iter().any(|known| known == key)
    {
        input.reject(
            &path("account_key"),
            &format!("The selected {} is invalid.", attribute(&path("account_key"))),
        );
    }
    // `date_format:Y-m-d` and `StorableDate`, without `bail`.
    if let Some(date) = row.get("date").filter(|date| !date.is_null()) {
        input.day(&path("date"), Some(date));
        input.storable_date(&path("date"), date);
    } else {
        input.required(&path("date"), None);
    }

    if !transactions {
        input.integer(&path("balance"), row.get("balance"));
        return Value::Object(kept(&row, &BALANCE_FIELDS));
    }

    input.integer(&path("amount"), row.get("amount"));
    if let Some(description) = input.required(&path("description"), row.get("description")) {
        input.text(&path("description"), description, 2000);
    }
    for (field, max) in [("notes", 5000), ("external_id", 255)] {
        if let Some(text) = filled(row.get(field)) {
            input.text(&path(field), text, max);
        }
    }
    if let Some(key) = filled(row.get("category_key"))
        && let Some(key) = input.text(&path("category_key"), key, usize::MAX)
        && !category_keys.iter().any(|known| known == key)
    {
        input.reject(
            &path("category_key"),
            &format!("The selected {} is invalid.", attribute(&path("category_key"))),
        );
    }
    if let Some(code) = filled(row.get("currency_code"))
        && let Some(code) = input.text(&path("currency_code"), code, usize::MAX)
        && !currencies::account_codes().any(|known| known == code)
    {
        input.reject(
            &path("currency_code"),
            &format!("The selected {} is invalid.", attribute(&path("currency_code"))),
        );
    }

    Value::Object(kept(&row, &TRANSACTION_FIELDS))
}

/// The import only takes the rows it announced: no chunk past the last one, and no more rows than
/// expected across the chunks.
async fn check_room(
    input: &mut RawInput,
    import: &Import,
    kind: ImportChunkKind,
    position: u32,
    rows: usize,
) -> laravel::Result<()> {
    let expected = import.expected_rows(kind);
    let message = translate("This import expects no more rows.");
    let chunks = (expected + MAX_ROWS as i64 - 1).div_euclid(MAX_ROWS as i64);
    if i64::from(position) >= chunks {
        input.reject("position", &message);
        return Ok(());
    }

    let staged_elsewhere = import
        .chunks()
        .filter(ImportChunk::kind.eq(kind) & ImportChunk::position.ne(position))
        .sum(ImportChunk::row_count)
        .await?
        .unwrap_or(0);
    if staged_elsewhere + rows as i64 > expected {
        input.reject("rows", &message);
    }

    Ok(())
}

fn plan_keys(import: &Import, section: &str) -> Vec<String> {
    import
        .plan_at(section)
        .and_then(Value::as_array)
        .map(|entries| {
            entries
                .iter()
                .map(|entry| match &entry["key"] {
                    Value::String(key) => key.clone(),
                    other => other.to_string(),
                })
                .collect()
        })
        .unwrap_or_default()
}
