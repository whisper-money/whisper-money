//! `App\Http\Controllers\Api\AccountImportConfigController`: the column mapping (or broker link)
//! an account's last import used, kept per account and kind so every device picks it up.

use std::sync::LazyLock;

use laravel::prelude::*;
use regex::Regex;
use serde_json::{Map, Value, json};

use crate::enums::{BrokerImportKind, ImportConfigType};
use crate::models::concerns::SoftDeletes;
use crate::models::{Account, AccountImportConfig, AccountPolicy, User};
use crate::rules::{RawInput, attribute, laravel_uuid};

/// The account number a MyInvestor current account's file names.
static ACCOUNT_NUMBER: LazyLock<Regex> = LazyLock::new(|| Regex::new("^[0-9]{10}$").expect("a valid pattern"));
/// The ISIN a MyInvestor fund's file is named after.
static ISIN: LazyLock<Regex> = LazyLock::new(|| Regex::new("^[A-Z]{2}[A-Z0-9]{9}[0-9]$").expect("a valid pattern"));

#[laravel::query]
pub struct TypeQuery {
    r#type: Option<Value>,
}

/// Every config of one type across the user's live accounts, so an import finds the account a
/// file went to last time.
// @parity route:GET /api/import-configs
// @parity form-request:App\Http\Requests\Api\ListAccountImportConfigsRequest
pub async fn index(
    Authenticated(user): Authenticated<User>,
    Query(query): Query<TypeQuery>,
) -> laravel::Result<Json<Value>> {
    let r#type = validated_type(query.r#type.as_ref())?;
    let account_ids = Account::query()
        .filter(Account::user_id.eq(user.id) & Account::not_deleted())
        .pluck(Account::id)
        .await?;
    let configs = AccountImportConfig::query()
        .filter(AccountImportConfig::r#type.eq(r#type) & AccountImportConfig::account_id.is_in(account_ids))
        .get()
        .await?;

    let data: Vec<Value> = configs
        .into_iter()
        .map(|config| json!({ "account_id": config.account_id, "config": config.config }))
        .collect();

    Ok(Json(json!({ "data": data })))
}

// @parity route:GET /api/accounts/{account}/import-config
pub async fn show(
    Authenticated(user): Authenticated<User>,
    account: Account,
    Query(query): Query<TypeQuery>,
) -> laravel::Result<Json<Value>> {
    user.authorize(AccountPolicy::view, &account).await?;
    let r#type = validated_type(query.r#type.as_ref())?;

    let config = account
        .import_configs()
        .filter(AccountImportConfig::r#type.eq(r#type))
        .first()
        .await?;

    Ok(Json(json!({ "data": config.map(|config| config.config) })))
}

/// Saves the config, replacing the account's previous one of that kind. The request is
/// validated before the owner is checked, as the form request runs before the controller.
// @parity route:PUT /api/accounts/{account}/import-config
pub async fn update(
    Authenticated(user): Authenticated<User>,
    account: Account,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let body: Value = request.parse()?;
    let (r#type, config) = validated_update(&user, &body).await?;
    user.authorize(AccountPolicy::update, &account).await?;

    let existing = account
        .import_configs()
        .filter(AccountImportConfig::r#type.eq(r#type))
        .first()
        .await?;
    match existing {
        Some(mut existing) => {
            existing.update().config(config.clone()).await?;
        }
        None => {
            AccountImportConfig::create()
                .account_id(account.id)
                .r#type(r#type)
                .config(config.clone())
                .await?;
        }
    }

    Ok(Json(json!({ "data": config })))
}

/// `type`: `required|enum`.
fn validated_type(value: Option<&Value>) -> laravel::Result<ImportConfigType> {
    let mut input = RawInput::default();
    let r#type = input
        .required("type", value)
        .and_then(|value| input_type(&mut input, value));

    Ok(input.validated(r#type)?)
}

fn input_type(input: &mut RawInput, value: &Value) -> Option<ImportConfigType> {
    let r#type = input.one_of("type", value, &ImportConfigType::ALL.map(ImportConfigType::value))?;

    ImportConfigType::ALL.into_iter().find(|known| known.value() == r#type)
}

/// `UpdateAccountImportConfigRequest`: the type, and a config with a column mapping, or a broker
/// link. Gives back `validated('config')`: only the keys a rule names, as sent.
// @parity form-request:App\Http\Requests\Api\UpdateAccountImportConfigRequest
async fn validated_update(user: &User, body: &Value) -> laravel::Result<(ImportConfigType, Value)> {
    let mut input = RawInput::default();
    let r#type = input
        .required("type", body.get("type"))
        .and_then(|value| input_type(&mut input, value));
    // Without `bail`, a missing or malformed config still gets its fields' own errors, read on
    // an empty config as `data_get` would.
    let empty = Map::new();
    let config = input.required("config", body.get("config")).and_then(|config| {
        let object = config.as_object();
        if object.is_none() {
            input.reject("config", "The config field must be an array.");
        }
        object
    });
    let config_is_valid = config.is_some();
    let config = config.unwrap_or(&empty);

    let kept = if body.get("type").and_then(Value::as_str) == Some(ImportConfigType::Broker.value()) {
        broker_config(user, config, &mut input).await?
    } else {
        column_mapping_config(config, &mut input)
    };
    let r#type = r#type.filter(|_| config_is_valid);

    Ok(input.validated(r#type.map(|r#type| (r#type, Value::Object(kept))))?)
}

fn column_mapping_config(config: &Map<String, Value>, input: &mut RawInput) -> Map<String, Value> {
    if let Some(mapping) = input.required("config.columnMapping", config.get("columnMapping"))
        && !mapping.is_object()
        && !mapping.is_array()
    {
        input.reject(
            "config.columnMapping",
            "The config.column mapping field must be an array.",
        );
    }
    if let Some(format) = input.required("config.dateFormat", config.get("dateFormat")) {
        input.text("config.dateFormat", format, 20);
    }
    if let Some(flag) = config.get("aiSuggested") {
        input.boolean("config.aiSuggested", flag);
    }

    kept(config, &["columnMapping", "dateFormat", "aiSuggested"])
}

async fn broker_config(
    user: &User,
    config: &Map<String, Value>,
    input: &mut RawInput,
) -> laravel::Result<Map<String, Value>> {
    if let Some(broker) = input.required("config.broker", config.get("broker")) {
        input.one_of(
            "config.broker",
            broker,
            &BrokerImportKind::ALL.map(BrokerImportKind::value),
        );
    }
    if let Some(account_id) = config.get("portfolioAccountId").filter(|value| !value.is_null()) {
        let field = "config.portfolioAccountId";
        match account_id.as_str().and_then(laravel_uuid) {
            None => input.reject(field, "The config.portfolio account id field must be a valid UUID."),
            Some(id) => {
                let owned = Account::query()
                    .filter(Account::id.eq(id) & Account::user_id.eq(user.id))
                    .exists()
                    .await?;
                if !owned {
                    input.reject(field, "The selected config.portfolio account id is invalid.");
                }
            }
        }
    }
    matching_text(
        "config.accountNumber",
        config.get("accountNumber"),
        &ACCOUNT_NUMBER,
        input,
    );
    matching_text("config.isin", config.get("isin"), &ISIN, input);
    input.date("config.lastImportedAt", config.get("lastImportedAt"));
    for field in ["lastValueMinor", "lastInvestedMinor"] {
        if let Some(value) = config.get(field).filter(|value| !value.is_null()) {
            input.integer(&format!("config.{field}"), Some(value));
        }
    }
    if let Some(value) = config.get("lastValueDate").filter(|value| !value.is_null()) {
        input.day("config.lastValueDate", Some(value));
    }

    Ok(kept(
        config,
        &[
            "broker",
            "portfolioAccountId",
            "accountNumber",
            "isin",
            "lastImportedAt",
            "lastValueMinor",
            "lastValueDate",
            "lastInvestedMinor",
        ],
    ))
}

/// `nullable|string|regex:…`: a value that is not text fails both rules, but the pattern reads a
/// number as written.
fn matching_text(field: &str, value: Option<&Value>, pattern: &Regex, input: &mut RawInput) {
    let Some(value) = value.filter(|value| !value.is_null()) else {
        return;
    };
    input.text(field, value, usize::MAX);
    let matches = match value {
        Value::String(text) => pattern.is_match(text),
        Value::Number(number) => pattern.is_match(&number.to_string()),
        _ => false,
    };
    if !matches {
        input.reject(field, &format!("The {} field format is invalid.", attribute(field)));
    }
}

/// The config's keys the rules name, in their order, when the request sent them.
fn kept(config: &Map<String, Value>, keys: &[&str]) -> Map<String, Value> {
    keys.iter()
        .filter_map(|key| config.get(*key).map(|value| ((*key).to_owned(), value.clone())))
        .collect()
}
