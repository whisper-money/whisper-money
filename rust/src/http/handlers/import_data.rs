//! `App\Http\Controllers\Api\ImportDataController`: what the import drawers read before a file
//! goes in.

use laravel::db::{self, col};
use laravel::prelude::*;
use laravel::str::Uuid;
use serde_json::{Map, Value, json};
use url::form_urlencoded;

use crate::enums::ImportConfigType;
use crate::http::handlers::translate;
use crate::http::middleware::shared_collections::{
    listed_automation_rules, listed_banks, listed_categories, listed_labels,
};
use crate::models::concerns::SoftDeletes;
use crate::models::{Account, AccountPolicy, User};
use crate::rules::{RawInput, laravel_size, laravel_uuid, array_entries, trimmed_input};
use crate::services::ai::gate;
use crate::services::ai::import_columns::{self, Column};

/// The user's accounts with their banks, categories, own banks, labels and automation rules.
// @parity route:GET /api/import/data
pub async fn index(Authenticated(user): Authenticated<User>) -> laravel::Result<Json<Value>> {
    let accounts = Account::query()
        .filter(Account::user_id.eq(user.id) & Account::not_deleted())
        .with(Account::bank)
        .order_by(Account::name)
        .get()
        .await?;

    Ok(Json(json!({
        "accounts": accounts,
        "categories": listed_categories(user.id).await?,
        "banks": listed_banks(user.id).await?,
        "labels": listed_labels(user.id).await?,
        "automationRules": listed_automation_rules(user.id).await?,
    })))
}

/// `ImportColumnSuggestionController`: the AI's guess at which column of a file holds what, for
/// the file's layout (each column's header and computed shape, never a cell value). `data` is
/// `null` when the AI couldn't answer and the client keeps its own mapping; `cached` says the answer
/// was served from an earlier identical request. A user `AiImportMappingGate` turns away is refused
/// before the body is read.
// @parity route:POST /api/import/column-suggestions
// @parity form-request:App\Http\Requests\Api\SuggestImportColumnsRequest
pub async fn column_suggestions(
    Authenticated(user): Authenticated<User>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    if !gate::import_mapping_allows(&user).await? {
        return Err(laravel::abort_with(403, "This action is unauthorized."));
    }

    let input = request_input(&request);
    let (kind, account_id, columns) = check_layout(&input).await?;

    let account = match account_id {
        Some(account_id) => {
            let account = Account::query()
                .filter(Account::id.eq(account_id) & Account::not_deleted())
                .first()
                .await?
                .ok_or_else(|| {
                    laravel::abort_with(
                        404,
                        format!("No query results for model [App\\Models\\Account] {account_id}"),
                    )
                })?;
            user.authorize(AccountPolicy::view, &account).await?;
            Some(account.id)
        }
        None => None,
    };

    Ok(Json(
        import_columns::suggest_cached(user.id, account, kind, &columns).await?,
    ))
}

/// `$request->all()` as the `web` group leaves it: the body's fields, then the query string's the
/// body doesn't have, strings trimmed and blank ones `null`. A bracketed query key (`rows[]=x`,
/// `rows[a]=x`) gathers its values into a list under the name before the bracket: the rules only
/// read such a field's name (to refuse it) or find it isn't the array of columns they want.
fn request_input(request: &Request) -> Map<String, Value> {
    let mut input = match request.parse::<Value>().map(trimmed_input) {
        Ok(Value::Object(fields)) => fields,
        Ok(Value::Array(items)) => items
            .into_iter()
            .enumerate()
            .map(|(index, item)| (index.to_string(), item))
            .collect(),
        _ => Map::new(),
    };
    let mut query = Map::new();
    for (key, value) in form_urlencoded::parse(request.uri().query().unwrap_or_default().as_bytes()) {
        let value = trimmed_input(Value::String(value.into_owned()));
        match key.split_once('[') {
            None => {
                query.insert(key.into_owned(), value);
            }
            Some((field, _)) => {
                let gathered = query
                    .entry(field.to_owned())
                    .or_insert_with(|| Value::Array(Vec::new()));
                if let Value::Array(values) = gathered {
                    values.push(value);
                }
            }
        }
    }
    for (field, value) in query {
        input.entry(field).or_insert(value);
    }

    input
}

/// `SuggestImportColumnsRequest`: its rules in their order (a `*` rule over every column before the
/// next rule), then `after()`'s refusal of any other field, which keeps the user's data out of the
/// request. The kind, the account named, and the columns.
async fn check_layout(input: &Map<String, Value>) -> laravel::Result<(ImportConfigType, Option<Uuid>, Vec<Column>)> {
    const MAX_COLUMNS: usize = 60;
    const MAX_LENGTH: usize = 120;
    const ALLOWED_KEYS: [&str; 3] = ["kind", "columns", "account_id"];

    let mut checks = RawInput::naming_fields_as_written();
    let kinds: Vec<&str> = ImportConfigType::COLUMN_MAPPED
        .iter()
        .map(|kind| kind.value())
        .collect();
    let kind = checks
        .required("kind", input.get("kind"))
        .and_then(|kind| checks.one_of("kind", kind, &kinds))
        .and_then(|kind| {
            ImportConfigType::COLUMN_MAPPED
                .into_iter()
                .find(|mapped| mapped.value() == kind)
        });

    let mut account_id = None;
    if let Some(value) = input.get("account_id").filter(|value| !value.is_null()) {
        match value.as_str().and_then(laravel_uuid) {
            None => checks.reject("account_id", "The account id field must be a valid UUID."),
            // `Rule::exists(Account::class)` reads the table, deleted accounts included.
            Some(id) if db::table("accounts").filter(col("id").eq(id)).exists().await? => account_id = Some(id),
            Some(_) => checks.reject("account_id", "The selected account id is invalid."),
        }
    }

    let columns_value = input.get("columns");
    if let Some(columns) = checks.required("columns", columns_value) {
        if columns.as_array().is_none() {
            checks.reject("columns", "The columns field must be a list.");
        }
        checks.max_items("columns", laravel_size(columns), MAX_COLUMNS);
    }
    let entries = array_entries(columns_value);
    for (key, column) in &entries {
        let field = format!("columns.{key}");
        if let Some(column) = checks.required(&field, Some(column)) {
            let only_header_and_shape = column
                .as_object()
                .is_some_and(|fields| fields.keys().all(|key| key == "header" || key == "shape"));
            if !only_header_and_shape {
                checks.reject(&field, &format!("The {field} field must be an array."));
            }
        }
    }
    for (key, column) in &entries {
        let field = format!("columns.{key}.header");
        match column.get("header").filter(|_| column.is_object()) {
            None => checks.reject(&field, &format!("The {field} field must be present.")),
            Some(Value::Null) => {}
            Some(header) => string_of_at_most(&mut checks, &field, header, MAX_LENGTH),
        }
    }
    for (key, column) in &entries {
        let field = format!("columns.{key}.shape");
        if let Some(shape) = checks.required(&field, column.get("shape").filter(|_| column.is_object())) {
            string_of_at_most(&mut checks, &field, shape, MAX_LENGTH);
        }
    }

    for key in input.keys().filter(|key| !ALLOWED_KEYS.contains(&key.as_str())) {
        checks.reject(key, &translate("This field is not accepted."));
    }

    match kind {
        Some(kind) if checks.is_valid() => Ok((kind, account_id, validated_columns(&entries))),
        _ => Err(checks.into_errors().into()),
    }
}

/// `string|max:N` on a value already known to be present: both checked, as Laravel goes on after a
/// failed rule, `max` measuring what isn't text as Laravel does.
fn string_of_at_most(checks: &mut RawInput, field: &str, value: &Value, max: usize) {
    if !value.is_string() {
        checks.reject(field, &format!("The {field} field must be a string."));
    }
    if laravel_size(value) > max {
        checks.reject(
            field,
            &format!("The {field} field must not be greater than {max} characters."),
        );
    }
}

/// The validated columns: each with its header (none when it was blank) and shape.
fn validated_columns(entries: &[(String, &Value)]) -> Vec<Column> {
    entries
        .iter()
        .map(|(_, column)| Column {
            header: column.get("header").and_then(Value::as_str).map(ToOwned::to_owned),
            shape: column
                .get("shape")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
        })
        .collect()
}
