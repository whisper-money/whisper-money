//! `ImportColumnSuggester`: asks TypeSafe AI's Jev which column of an imported file holds each
//! field. One request per file, one `choice` question per field, whose options are the file's
//! columns plus "none". Jev only ever sees each column's header and its computed shape, never a cell
//! value.
//!
//! Answers are cached per user, account, kind and column layout, so asking again for the same file
//! never reaches Jev. A failed answer is not cached.

use laravel::cache;
use laravel::str::Uuid;
use laravel::time::ToSpan;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use super::jev;
use crate::config::ai_import_mapping::AiImportMapping;
use crate::enums::ImportConfigType;
use crate::support::{json_encoding, loose_casts};

/// The choice for "no column holds this".
const NO_COLUMN: &str = "none";

/// A column of the file: its header (`None` when it has none) and the shape of its values.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Column {
    pub header: Option<String>,
    pub shape: String,
}

/// The fields to place, each with its instructions to Jev. Their names are the keys of the client's
/// `ColumnMapping` (resources/js/types/import.ts) and `BalanceColumnMapping`
/// (resources/js/types/balance-import.ts). A broker file has its own reader: the request refuses
/// the kind, so it has none.
fn fields(kind: ImportConfigType) -> &'static [(&'static str, &'static str)] {
    match kind {
        ImportConfigType::Transaction => &[
            (
                "transaction_date",
                "Pick the column holding the date each bank transaction happened. When the file has both a booking/operation date and a value date, prefer the booking/operation date.",
            ),
            (
                "description",
                "Pick the column holding the free-text description, concept or reference of each transaction. Not the counterparty name column when a separate description exists.",
            ),
            (
                "amount",
                "Pick the column holding the amount of money each transaction moved (signed or unsigned). Not the running balance, a fee or a tax column.",
            ),
            (
                "currency",
                "Pick the column holding the currency code or symbol of each transaction amount (e.g. EUR, USD, €).",
            ),
            (
                "balance",
                "Pick the column holding the account balance after each transaction (the running balance). Not the transaction amount.",
            ),
            (
                "creditor_name",
                "Pick the column holding the name of who received the money (payee, beneficiary, merchant).",
            ),
            (
                "debtor_name",
                "Pick the column holding the name of who sent the money (payer, ordering party).",
            ),
            (
                "transaction_type",
                "Pick the column saying only whether each transaction is money in or money out (e.g. debit/credit, Af/Bij, in/out, D/C). Not a column describing the kind of operation (card payment, transfer).",
            ),
        ],
        ImportConfigType::Balance => &[
            (
                "balance_date",
                "Pick the column holding the date each balance was recorded.",
            ),
            (
                "balance",
                "Pick the column holding the account balance or market value on that date. Not a contribution or invested amount.",
            ),
            (
                "invested_amount",
                "Pick the column holding the amount of money invested or contributed so far (cost basis). Not the current balance or market value.",
            ),
        ],
        ImportConfigType::Broker => &[],
    }
}

/// `suggestCached()`: the suggestion for this layout, `{data, cached}`, from the cache when the same
/// user asked for it before on the same account and kind. `data` is `null` when Jev couldn't answer.
///
/// # Errors
///
/// Fails when the cache can't be read or written, or the request can't be sent at all.
pub async fn suggest_cached(
    user_id: Uuid,
    account_id: Option<Uuid>,
    kind: ImportConfigType,
    columns: &[Column],
) -> laravel::Result<Value> {
    let config = AiImportMapping::current().await?;
    let key = cache_key(user_id, account_id, kind, columns);
    // PHP keeps an array; what isn't one is a miss. So is an entry that can't be read (one PHP
    // serialized, while both apps share the store): asking Jev again beats failing the import.
    let cached: Option<Value> = cache::get(&key).await.ok().flatten();
    if let Some(cached @ Value::Object(_)) = cached {
        return Ok(json!({ "data": cached, "cached": true }));
    }

    let suggestions = suggest(&config, kind, columns).await?;
    if let Some(suggestions) = &suggestions {
        cache::put(&key, suggestions, config.cache_ttl_days.days()).await?;
    }

    Ok(json!({ "data": suggestions, "cached": false }))
}

fn cache_key(user_id: Uuid, account_id: Option<Uuid>, kind: ImportConfigType, columns: &[Column]) -> String {
    let layout: Vec<Value> = columns
        .iter()
        .map(|column| json!([column.header, column.shape]))
        .collect();
    let digest = hex::encode(Sha256::digest(json_encoding::encode(&Value::Array(layout)).as_bytes()));
    let account = account_id.map_or_else(|| "none".to_owned(), |id| id.to_string());

    format!("ai-import-mapping:{user_id}:{account}:{}:{digest}", kind.value())
}

/// The header (and position, which tells apart repeated headers) suggested per field, or `None`
/// when Jev couldn't answer, which is reported.
async fn suggest(
    config: &AiImportMapping,
    kind: ImportConfigType,
    columns: &[Column],
) -> laravel::Result<Option<Value>> {
    let attempts = u32::try_from(config.attempts).unwrap_or(0);
    let Some(response) = jev::send(&body(kind, columns), config.timeout_seconds, attempts).await? else {
        let message = format!(
            "Jev failed transiently on all {} attempts at an import column suggestion.",
            config.attempts
        );
        report_throttled(config, "exhausted", laravel::Error::msg(message)).await?;

        return Ok(None);
    };

    if response.failed() {
        if let Err(error) = response.ensure_successful() {
            report_throttled(config, "rejected", error.into()).await?;
        }

        return Ok(None);
    }

    // `$response->json()`: what isn't JSON reads as nothing.
    let answers = response
        .json::<Value>()
        .ok()
        .and_then(|body| body.get("answers").cloned())
        .unwrap_or(Value::Null);
    if !answers_any_field(kind, columns, &answers) {
        let message = format!(
            "Jev answered an import column suggestion ({}) without a single readable field.",
            response.status().as_u16()
        );
        report_throttled(config, "malformed", laravel::Error::msg(message)).await?;

        return Ok(None);
    }

    Ok(Some(suggestions(config, kind, columns, &answers)))
}

/// Reports a failure at most once every few minutes per kind of failure, so a Jev outage shows up
/// without one report per file every user imports.
async fn report_throttled(config: &AiImportMapping, reason: &str, error: laravel::Error) -> laravel::Result<()> {
    let key = format!("ai-import-mapping:reported:{reason}");
    if cache::add(&key, true, config.report_every_minutes.minutes()).await? {
        laravel::report(error);
    }

    Ok(())
}

/// The column a choice names, when it names one of the file's: `is_numeric($choice)` and
/// `isset($columns[(int) $choice])`.
fn chosen_column(choice: Option<&Value>, columns: &[Column]) -> Option<usize> {
    let choice = choice.filter(|choice| loose_casts::is_numeric(choice))?;

    usize::try_from(loose_casts::int(choice))
        .ok()
        .filter(|index| *index < columns.len())
}

/// Whether at least one field came back readable: a choice that is "none" or one of the file's
/// columns, with a numeric confidence. A 200 without any is not an answer, and must not be cached
/// as one.
fn answers_any_field(kind: ImportConfigType, columns: &[Column], answers: &Value) -> bool {
    fields(kind).iter().any(|(field, _)| {
        let Some(answer) = answers
            .get(field)
            .filter(|answer| answer.is_object() || answer.is_array())
        else {
            return false;
        };
        if !answer.get("confidence").is_some_and(loose_casts::is_numeric) {
            return false;
        }
        let choice = answer.get("choice");

        choice.and_then(Value::as_str) == Some(NO_COLUMN) || chosen_column(choice, columns).is_some()
    })
}

fn body(kind: ImportConfigType, columns: &[Column]) -> Value {
    let mut criteria = Map::new();
    let mut state = Vec::new();
    for (index, column) in columns.iter().enumerate() {
        criteria.insert(index.to_string(), Value::String(label(column)));
        state.push(json!({ "index": index, "header": column.header, "shape": column.shape }));
    }
    criteria.insert(NO_COLUMN.to_owned(), Value::String("No column holds this".to_owned()));

    let questions: Map<String, Value> = fields(kind)
        .iter()
        .map(|(field, instructions)| {
            let question = json!({
                "type": "choice",
                "instructions": format!(
                    "These are the columns of a bank export file a personal-finance app user is importing, each with its header and the shape of its values. {instructions} Choose \"none\" if no column fits; do not guess."
                ),
                "criteria": criteria,
            });

            ((*field).to_owned(), question)
        })
        .collect();

    json!({
        "model": jev::model(),
        "state": { "columns": state },
        "questions": questions,
    })
}

/// What Jev is shown for a column: its header, or its shape when it has none.
fn label(column: &Column) -> String {
    match &column.header {
        Some(header) if !header.trim().is_empty() => header.clone(),
        _ => format!("(unnamed column, {})", column.shape),
    }
}

fn suggestions(config: &AiImportMapping, kind: ImportConfigType, columns: &[Column], answers: &Value) -> Value {
    let suggestions: Map<String, Value> = fields(kind)
        .iter()
        .map(|(field, _)| {
            let answer = answers.get(field);
            let confidence = answer
                .and_then(|answer| answer.get("confidence"))
                .map_or(0.0, loose_casts::float);
            let index = chosen_column(answer.and_then(|answer| answer.get("choice")), columns)
                .filter(|_| confidence >= config.min_confidence);

            let suggestion = json!({
                "column": index.and_then(|index| columns[index].header.clone()),
                "index": index,
                "confidence": confidence,
            });

            ((*field).to_owned(), suggestion)
        })
        .collect();

    Value::Object(suggestions)
}
