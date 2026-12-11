//! `StoreFullImportRequest` and the `ImportPlanValidator` its `after` hook runs: what a new full
//! import may ask for, checked rule by rule as Laravel would, with the wildcard rules applied to
//! each account and category of the plan.

use std::collections::{HashMap, HashSet};

use laravel::str::Uuid;
use serde_json::{Map, Value, json};

use crate::currencies;
use crate::enums::{CategoryType, ImportAccountAction, ImportCategoryAction, ImportMode, ImportSource, PALETTE};
use crate::http::handlers::translate;
use crate::models::concerns::{BelongsToSpace, SoftDeletes};
use crate::models::{Account, Bank, Category, User};
use crate::rules::{RawInput, attribute, laravel_uuid};
use crate::services::imports::accounts::{TRANSACTIONAL_TYPES, mappable};

const ACCOUNT_FIELDS: [&str; 11] = [
    "key",
    "action",
    "name",
    "type",
    "currency_code",
    "bank_id",
    "new_bank_name",
    "iban",
    "target_account_id",
    "merge_into_key",
    "archive",
];
const CATEGORY_FIELDS: [&str; 8] = [
    "key",
    "action",
    "category_id",
    "name",
    "parent_key",
    "type",
    "icon",
    "color",
];
/// The plan key of the transfers the file says to leave out of the totals.
const IGNORED_ROWS_KEY: &str = "ignored";
const PROFILE_FIELDS: [&str; 4] = ["columns", "date_format", "category_separator", "split_accounts"];

/// The plan as `validated()` gives it back: only the keys a rule names.
pub struct ValidPlan {
    pub source: ImportSource,
    pub file_name: Option<String>,
    pub mode: ImportMode,
    pub profile: Value,
    pub accounts: Vec<Value>,
    pub categories: Vec<Value>,
    pub expected_transactions: i64,
    pub expected_balances: i64,
}

// @parity form-request:App\Http\Requests\Api\StoreFullImportRequest
pub async fn validate(user: &User, space_id: Uuid, body: &Value) -> laravel::Result<ValidPlan> {
    let mut input = RawInput::default();

    let source = input
        .required("source", body.get("source"))
        .and_then(|value| enum_value::<ImportSource>(&mut input, "source", value));
    if let Some(name) = filled(body.get("file_name")) {
        input.text("file_name", name, 255);
    }
    let mode = input
        .required("mode", body.get("mode"))
        .and_then(|value| enum_value::<ImportMode>(&mut input, "mode", value));
    confirm_wipe(&mut input, body);
    let profile = profile(&mut input, body.get("profile"));
    let accounts = accounts(&mut input, user, body.get("accounts")).await?;
    let categories = categories(&mut input, body.get("categories"));
    let expected_transactions = bounded_integer(&mut input, "expected_transactions", body, 1, 100_000);
    let expected_balances = bounded_integer(&mut input, "expected_balances", body, 0, 200_000);

    if input.is_valid() {
        validate_plan(&mut input, user, space_id, body).await?;
    }

    let checked = (|| {
        Some(ValidPlan {
            source: source?,
            file_name: filled(body.get("file_name")).and_then(Value::as_str).map(str::to_owned),
            mode: mode?,
            profile,
            accounts: accounts?,
            categories: categories?,
            expected_transactions: expected_transactions?,
            expected_balances: expected_balances?,
        })
    })();

    Ok(input.validated(checked)?)
}

/// `required_if:mode,wipe|accepted_if:mode,wipe`.
fn confirm_wipe(input: &mut RawInput, body: &Value) {
    if body.get("mode").and_then(Value::as_str) != Some("wipe") {
        return;
    }
    // `accepted_if` is implicit: a missing confirmation fails it as well as `required`.
    let value = input.required("confirm_wipe", body.get("confirm_wipe"));
    let accepted = value.is_some_and(|value| {
        matches!(value, Value::Bool(true))
            || value.as_i64() == Some(1)
            || value
                .as_str()
                .is_some_and(|text| ["yes", "on", "1", "true"].contains(&text))
    });
    if !accepted {
        input.reject(
            "confirm_wipe",
            "The confirm wipe field must be accepted when mode is wipe.",
        );
    }
}

/// The column layout the wizard read the file with, kept for the next import from that app.
fn profile(input: &mut RawInput, value: Option<&Value>) -> Value {
    let Some(profile) = filled(value) else {
        return Value::Null;
    };
    let Some(fields) = array_of(input, "profile", profile) else {
        return Value::Null;
    };

    if let Some(columns) = filled(fields.get("columns"))
        && let Some(items) = array_of(input, "profile.columns", columns)
    {
        input.max_items("profile.columns", items.len(), 20);
        for (key, column) in &items {
            if let Some(column) = filled(Some(column)) {
                input.text(&format!("profile.columns.{key}"), column, 255);
            }
        }
    }
    for (field, max) in [("date_format", 20), ("category_separator", 5)] {
        if let Some(text) = filled(fields.get(field)) {
            input.text(&format!("profile.{field}"), text, max);
        }
    }
    if let Some(flag) = filled(fields.get("split_accounts")) {
        input.boolean("profile.split_accounts", flag);
    }

    // An empty PHP array stays a list once stored.
    let kept = kept(&fields, &PROFILE_FIELDS);
    if kept.is_empty() {
        json!([])
    } else {
        Value::Object(kept)
    }
}

async fn accounts(input: &mut RawInput, user: &User, value: Option<&Value>) -> laravel::Result<Option<Vec<Value>>> {
    let Some(entries) = input
        .required("accounts", value)
        .and_then(|value| list_of(input, "accounts", value))
    else {
        return Ok(None);
    };
    input.max_items("accounts", entries.len(), 200);
    distinct(input, "accounts", &entries);

    let types: Vec<&str> = TRANSACTIONAL_TYPES.iter().map(|r#type| r#type.as_str()).collect();
    let codes: Vec<&str> = currencies::account_codes().collect();
    let mut kept_entries = Vec::with_capacity(entries.len());
    for (index, entry) in entries.iter().enumerate() {
        let path = |field: &str| format!("accounts.{index}.{field}");
        let creating = entry.get("action").and_then(Value::as_str) == Some("create");

        if let Some(key) = input.required(&path("key"), entry.get("key")) {
            input.text(&path("key"), key, 255);
        }
        if let Some(action) = input.required(&path("action"), entry.get("action")) {
            enum_value::<ImportAccountAction>(input, &path("action"), action);
        }
        if let Some(name) = required_if(input, index, "accounts", "name", entry, creating.then_some("create")) {
            input.text(&path("name"), name, 255);
        }
        if let Some(r#type) = required_if(input, index, "accounts", "type", entry, creating.then_some("create")) {
            input.one_of(&path("type"), r#type, &types);
        }
        if let Some(code) = required_if(
            input,
            index,
            "accounts",
            "currency_code",
            entry,
            creating.then_some("create"),
        ) {
            input.one_of(&path("currency_code"), code, &codes);
        }
        if let Some(bank_id) = filled(entry.get("bank_id")) {
            bank_exists(input, user, &path("bank_id"), bank_id).await?;
        }
        for (field, max) in [("new_bank_name", 255), ("iban", 64)] {
            if let Some(text) = filled(entry.get(field)) {
                input.text(&path(field), text, max);
            }
        }
        let mapping = (entry.get("action").and_then(Value::as_str) == Some("map")).then_some("map");
        if let Some(target) = required_if(input, index, "accounts", "target_account_id", entry, mapping) {
            uuid(input, &path("target_account_id"), target);
        }
        let merging = (entry.get("action").and_then(Value::as_str) == Some("merge")).then_some("merge");
        if let Some(key) = required_if(input, index, "accounts", "merge_into_key", entry, merging) {
            input.text(&path("merge_into_key"), key, 255);
        }
        if let Some(flag) = filled(entry.get("archive")) {
            input.boolean(&path("archive"), flag);
        }

        kept_entries.push(Value::Object(kept(entry, &ACCOUNT_FIELDS)));
    }

    Ok(Some(kept_entries))
}

fn categories(input: &mut RawInput, value: Option<&Value>) -> Option<Vec<Value>> {
    let Some(value) = value else {
        input.reject("categories", "The categories field must be present.");
        return None;
    };
    let entries = list_of(input, "categories", value)?;
    input.max_items("categories", entries.len(), 2000);
    distinct(input, "categories", &entries);

    let types: Vec<String> = CategoryType::ALL
        .iter()
        .map(|r#type| json!(r#type).as_str().unwrap_or_default().to_owned())
        .collect();
    let types: Vec<&str> = types.iter().map(String::as_str).collect();
    let mut kept_entries = Vec::with_capacity(entries.len());
    for (index, entry) in entries.iter().enumerate() {
        let path = |field: &str| format!("categories.{index}.{field}");
        let action = entry.get("action").and_then(Value::as_str);
        let creating = (action == Some("create")).then_some("create");

        if let Some(key) = input.required(&path("key"), entry.get("key")) {
            input.text(&path("key"), key, 800);
        }
        if let Some(action) = input.required(&path("action"), entry.get("action")) {
            enum_value::<ImportCategoryAction>(input, &path("action"), action);
        }
        let matching = (action == Some("match")).then_some("match");
        if let Some(id) = required_if(input, index, "categories", "category_id", entry, matching) {
            uuid(input, &path("category_id"), id);
        }
        if let Some(name) = required_if(input, index, "categories", "name", entry, creating) {
            input.text(&path("name"), name, 255);
        }
        if let Some(parent) = filled(entry.get("parent_key")) {
            input.text(&path("parent_key"), parent, 800);
        }
        if let Some(r#type) = filled(entry.get("type")) {
            input.one_of(&path("type"), r#type, &types);
        }
        if let Some(icon) = required_if(input, index, "categories", "icon", entry, creating) {
            input.text(&path("icon"), icon, 64);
        }
        if let Some(color) = required_if(input, index, "categories", "color", entry, creating) {
            input.one_of(&path("color"), color, &PALETTE);
        }

        kept_entries.push(Value::Object(kept(entry, &CATEGORY_FIELDS)));
    }

    Some(kept_entries)
}

/// `ImportPlanValidator::validate`: what the rules can't see on their own, run once they pass.
async fn validate_plan(input: &mut RawInput, user: &User, space_id: Uuid, body: &Value) -> laravel::Result<()> {
    let entries = |section: &str| -> Vec<Map<String, Value>> {
        body.get(section)
            .and_then(Value::as_array)
            .map(|items| items.iter().filter_map(|item| item.as_object().cloned()).collect())
            .unwrap_or_default()
    };
    let mode = body.get("mode").and_then(Value::as_str);
    validate_accounts(input, user, space_id, &entries("accounts"), mode).await?;
    validate_categories(input, user, space_id, &entries("categories")).await
}

async fn validate_accounts(
    input: &mut RawInput,
    user: &User,
    space_id: Uuid,
    accounts: &[Map<String, Value>],
    mode: Option<&str>,
) -> laravel::Result<()> {
    let mut actions: HashMap<String, Option<&str>> = HashMap::new();
    for entry in accounts {
        actions.insert(as_key(entry.get("key")), entry.get("action").and_then(Value::as_str));
    }
    let receiving: HashSet<&String> = actions
        .iter()
        .filter(|(_, action)| matches!(action, Some("create" | "map")))
        .map(|(key, _)| key)
        .collect();
    if receiving.is_empty() {
        input.reject("accounts", &translate("Pick at least one account to import into."));
    }

    let mappable_ids: HashSet<String> = Account::query()
        .filter(mappable(user.id, Some(space_id)))
        .pluck(Account::id)
        .await?
        .into_iter()
        .map(|id| id.to_string())
        .collect();

    for (index, entry) in accounts.iter().enumerate() {
        let action = entry.get("action").and_then(Value::as_str);
        if action == Some("map") && mode == Some("wipe") {
            input.reject(
                &format!("accounts.{index}.action"),
                &translate(
                    "Starting from scratch deletes your manual accounts, so nothing can be added to one of them.",
                ),
            );
        }
        if action == Some("map") && !mappable_ids.contains(&as_key(entry.get("target_account_id"))) {
            input.reject(
                &format!("accounts.{index}.target_account_id"),
                &translate("Imports can only go into one of your manual accounts."),
            );
        }
        let merge_into = as_key(entry.get("merge_into_key"));
        let into_itself = entry.get("key").is_some_and(|key| *key == json!(merge_into));
        if action == Some("merge") && (into_itself || !receiving.contains(&merge_into)) {
            input.reject(
                &format!("accounts.{index}.merge_into_key"),
                &translate("An account can only be merged into one that is imported."),
            );
        }
    }

    Ok(())
}

async fn validate_categories(
    input: &mut RawInput,
    user: &User,
    space_id: Uuid,
    categories: &[Map<String, Value>],
) -> laravel::Result<()> {
    let own_types: HashMap<String, CategoryType> = Category::query()
        .filter(Category::user_id.eq(user.id) & Category::for_space(space_id) & Category::not_deleted())
        .get()
        .await?
        .into_iter()
        .map(|category| (category.id.to_string(), category.r#type))
        .collect();
    let parent_map: HashMap<Uuid, Option<Uuid>> = Category::query()
        .filter(Category::user_id.eq(user.id) & Category::not_deleted())
        .get()
        .await?
        .into_iter()
        .map(|category| (category.id, category.parent_id))
        .collect();
    let mut by_key: HashMap<String, &Map<String, Value>> = HashMap::new();
    for entry in categories {
        by_key.insert(as_key(entry.get("key")), entry);
    }

    for (index, entry) in categories.iter().enumerate() {
        let path = |field: &str| format!("categories.{index}.{field}");
        let action = entry.get("action").and_then(Value::as_str);
        if action == Some("match") && !own_types.contains_key(&as_key(entry.get("category_id"))) {
            input.reject(&path("category_id"), &translate("That category is not one of yours."));
        }
        if action == Some("create") {
            validate_created_category(input, index, entry, &by_key, &parent_map);
        }
        if entry.get("key").and_then(Value::as_str) == Some(IGNORED_ROWS_KEY) && !is_transfer(entry, &own_types) {
            input.reject(
                &path("category_id"),
                &translate("Ignored transactions go to a transfer category."),
            );
        }
    }

    Ok(())
}

fn is_transfer(entry: &Map<String, Value>, own_types: &HashMap<String, CategoryType>) -> bool {
    let r#type = if entry.get("action").and_then(Value::as_str) == Some("match") {
        own_types.get(&as_key(entry.get("category_id"))).copied()
    } else {
        entry
            .get("type")
            .cloned()
            .and_then(|value| serde_json::from_value(value).ok())
    };

    r#type == Some(CategoryType::Transfer) && entry.get("parent_key").is_none_or(Value::is_null)
}

fn validate_created_category(
    input: &mut RawInput,
    index: usize,
    entry: &Map<String, Value>,
    by_key: &HashMap<String, &Map<String, Value>>,
    parent_map: &HashMap<Uuid, Option<Uuid>>,
) {
    let path = |field: &str| format!("categories.{index}.{field}");
    let parent_key = entry.get("parent_key").filter(|value| !value.is_null());

    if parent_key.is_none() && filled(entry.get("type")).is_none() {
        input.reject(&path("type"), &translate("A new category needs a type."));
    }

    if let Some(parent_key) = parent_key {
        let parent_key = as_key(Some(parent_key));
        if !by_key.contains_key(&parent_key) || entry.get("key") == Some(&json!(parent_key)) {
            input.reject(
                &path("parent_key"),
                &translate("The parent category is not part of the import."),
            );
            return;
        }
    }

    if depth_of(entry, by_key, parent_map) > Category::MAX_DEPTH {
        input.reject(
            &path("parent_key"),
            &translate("Categories can only be nested :depth levels deep.")
                .replace(":depth", &Category::MAX_DEPTH.to_string()),
        );
    }
}

/// How deep a new category would sit: the plan's own levels, plus the existing tree above the
/// first category of the user's the plan hangs it under.
fn depth_of(
    entry: &Map<String, Value>,
    by_key: &HashMap<String, &Map<String, Value>>,
    parent_map: &HashMap<Uuid, Option<Uuid>>,
) -> usize {
    let mut depth = 1;
    let mut current = entry;

    while let Some(parent_key) = current.get("parent_key").filter(|value| !value.is_null())
        && depth <= Category::MAX_DEPTH
    {
        let Some(parent) = by_key.get(&as_key(Some(parent_key))) else {
            break;
        };
        current = parent;

        if current.get("action").and_then(Value::as_str) == Some("match") {
            let id = current
                .get("category_id")
                .and_then(Value::as_str)
                .and_then(|id| id.parse().ok());
            return depth + chain_length(id, parent_map);
        }

        depth += 1;
    }

    depth
}

/// `CategoryTree::ancestorAndSelfIds` counted: the category and its ancestors, at most one level
/// past the deepest a tree may go. An id the map doesn't know still counts as itself.
fn chain_length(id: Option<Uuid>, parent_map: &HashMap<Uuid, Option<Uuid>>) -> usize {
    let Some(mut current) = id else {
        return 1;
    };
    let mut length = 0;
    while length < Category::MAX_DEPTH + 1 {
        length += 1;
        match parent_map.get(&current).copied().flatten() {
            Some(parent) => current = parent,
            None => break,
        }
    }

    length
}

/// `nullable|uuid|exists:banks,id` among the shared catalog and the user's own banks.
async fn bank_exists(input: &mut RawInput, user: &User, field: &str, value: &Value) -> laravel::Result<()> {
    let Some(id) = uuid(input, field, value) else {
        return Ok(());
    };
    let exists = Bank::query()
        .filter(Bank::id.eq(id) & (Bank::user_id.is_null() | Bank::user_id.eq(user.id)))
        .exists()
        .await?;
    if !exists {
        input.reject(field, &format!("The selected {} is invalid.", attribute(field)));
    }

    Ok(())
}

fn uuid(input: &mut RawInput, field: &str, value: &Value) -> Option<Uuid> {
    let id = value.as_str().and_then(laravel_uuid);
    if id.is_none() {
        input.reject(field, &format!("The {} field must be a valid UUID.", attribute(field)));
    }

    id
}

/// `required_if:<section>.*.action,<value>`: the field, when present; its error when the entry's
/// action asks for it and it is missing.
fn required_if<'a>(
    input: &mut RawInput,
    index: usize,
    section: &str,
    field: &str,
    entry: &'a Map<String, Value>,
    action: Option<&str>,
) -> Option<&'a Value> {
    let value = filled(entry.get(field));
    if value.is_none()
        && let Some(action) = action
    {
        input.reject(
            &format!("{section}.{index}.{field}"),
            &format!(
                "The {} field is required when {} is {action}.",
                attribute(&format!("{section}.{index}.{field}")),
                attribute(&format!("{section}.{index}.action")),
            ),
        );
    }

    value
}

/// `distinct` on `<section>.*.key`: every entry whose key another entry shares.
fn distinct(input: &mut RawInput, section: &str, entries: &[Map<String, Value>]) {
    let mut counts: HashMap<String, usize> = HashMap::new();
    for entry in entries {
        if let Some(key) = filled(entry.get("key")) {
            *counts.entry(as_key(Some(key))).or_default() += 1;
        }
    }
    for (index, entry) in entries.iter().enumerate() {
        if filled(entry.get("key")).is_some_and(|key| counts[&as_key(Some(key))] > 1) {
            let field = format!("{section}.{index}.key");
            input.reject(
                &field,
                &format!("The {} field has a duplicate value.", attribute(&field)),
            );
        }
    }
}

/// `required|integer|min|max`.
fn bounded_integer(input: &mut RawInput, field: &str, body: &Value, min: i64, max: i64) -> Option<i64> {
    let value = input.integer(field, body.get(field))?;
    if value < min {
        input.reject(
            field,
            &format!("The {} field must be at least {min}.", attribute(field)),
        );
        return None;
    }
    if value > max {
        input.reject(
            field,
            &format!("The {} field must not be greater than {max}.", attribute(field)),
        );
        return None;
    }

    Some(value)
}

/// `Rule::enum`: a value the enum has.
fn enum_value<T: serde::de::DeserializeOwned>(input: &mut RawInput, field: &str, value: &Value) -> Option<T> {
    let parsed = value
        .as_str()
        .and_then(|text| serde_json::from_value(Value::String(text.to_owned())).ok());
    if parsed.is_none() {
        input.reject(field, &format!("The selected {} is invalid.", attribute(field)));
    }

    parsed
}

/// The `array` rule on a list: its entries, an entry that isn't an object read as empty, as
/// `data_get` reads a wildcard rule's field on it.
fn list_of(input: &mut RawInput, field: &str, value: &Value) -> Option<Vec<Map<String, Value>>> {
    let items: Vec<&Value> = match value {
        Value::Array(items) => items.iter().collect(),
        Value::Object(entries) => entries.values().collect(),
        _ => {
            input.reject(field, &format!("The {} field must be an array.", attribute(field)));
            return None;
        }
    };

    Some(
        items
            .into_iter()
            .map(|item| item.as_object().cloned().unwrap_or_default())
            .collect(),
    )
}

/// The `array` rule on a keyed value.
fn array_of(input: &mut RawInput, field: &str, value: &Value) -> Option<Map<String, Value>> {
    match value {
        Value::Object(entries) => Some(entries.clone()),
        Value::Array(items) => Some(
            items
                .iter()
                .enumerate()
                .map(|(index, item)| (index.to_string(), item.clone()))
                .collect(),
        ),
        _ => {
            input.reject(field, &format!("The {} field must be an array.", attribute(field)));
            None
        }
    }
}

/// A value a `nullable` rule doesn't skip: present, not `null` and not blank.
pub(super) fn filled(value: Option<&Value>) -> Option<&Value> {
    value.filter(|value| match value {
        Value::Null => false,
        Value::String(text) => !text.trim().is_empty(),
        _ => true,
    })
}

/// A plan key as PHP compares one: a string as is, any other scalar as its text.
fn as_key(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(text)) => text.clone(),
        None | Some(Value::Null) => String::new(),
        Some(other) => other.to_string(),
    }
}

/// The keys a rule names, in the rules' order, when the request sent them.
pub(super) fn kept(entry: &Map<String, Value>, fields: &[&str]) -> Map<String, Value> {
    fields
        .iter()
        .filter_map(|field| entry.get(*field).map(|value| ((*field).to_owned(), value.clone())))
        .collect()
}
