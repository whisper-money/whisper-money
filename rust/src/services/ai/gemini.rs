//! `App\Services\Ai\GeminiCategorizationBackend` and its `TransactionCategorizationAgent`: the whole
//! chunk in one structured prompt to the configured laravel/ai provider.

use serde_json::{Map, Value, json};

use super::catalog::CategoryCatalog;
use super::client::{self, Prompt};
use super::signals;
use crate::config::ai::AiCategorization;
use crate::models::Transaction;
use crate::support::json_encoding;

/// `TransactionCategorizationAgent::instructions()`.
pub const INSTRUCTIONS: &str = include_str!("prompts/transaction_categorization.txt");

/// `TransactionCategorizationAgent::schema()`, as laravel/ai's `ObjectSchema` writes it.
#[must_use]
pub fn schema() -> Value {
    json!({
        "additionalProperties": false,
        "properties": {
            "results": {
                "items": {
                    "properties": {
                        "ref": { "type": "string" },
                        "category_index": { "type": "integer" },
                        "confidence": { "type": "number" },
                        "merchant_unambiguous": { "type": "boolean" },
                    },
                    "type": "object",
                    "required": ["ref", "confidence", "merchant_unambiguous"],
                    "additionalProperties": false,
                },
                "type": "array",
            },
        },
        "type": "object",
        "required": ["results"],
    })
}

/// `GeminiCategorizationBackend::categorize()`: the model's raw answers for the chunk.
///
/// # Errors
///
/// Fails when the provider can't be reached or its answer read.
pub async fn categorize(chunk: &[Transaction], catalog: &CategoryCatalog) -> laravel::Result<Vec<Value>> {
    let model = laravel::config().section::<AiCategorization>().model.clone();

    categorize_with(chunk, catalog, &model).await
}

/// [`categorize`] with `model` in place of `ai_categorization.model`, as `ai:categorization-eval
/// --gemini-model` sets it.
///
/// # Errors
///
/// Fails when the provider can't be reached or its answer read.
pub async fn categorize_with(
    chunk: &[Transaction],
    catalog: &CategoryCatalog,
    model: &str,
) -> laravel::Result<Vec<Value>> {
    let transactions: Vec<Value> = chunk
        .iter()
        .map(|transaction| {
            let mut item = Map::from_iter([("ref".to_owned(), json!(transaction.id))]);
            item.extend(signals::of(transaction));

            Value::Object(item)
        })
        .collect();
    let text =
        json_encoding::encode_unescaped(&json!({ "transactions": transactions, "categories": catalog.options() }));
    let config = laravel::config().section::<AiCategorization>().clone();
    let schema = schema();
    let answer = client::send(&Prompt {
        instructions: INSTRUCTIONS,
        schema: Some(&schema),
        text: &text,
        provider: &config.provider,
        model,
        timeout_seconds: client::DEFAULT_TIMEOUT_SECONDS,
    })
    .await?;

    Ok(match answer.structured.get("results") {
        Some(Value::Array(results)) => results.clone(),
        Some(Value::Object(results)) => results.values().cloned().collect(),
        _ => Vec::new(),
    })
}
