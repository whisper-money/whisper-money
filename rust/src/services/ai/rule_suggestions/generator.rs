//! `App\Services\Ai\LaravelAiRuleSuggestionGenerator` and its `RuleSuggestionAgent`: the groups,
//! in prompts of `ai_suggestions.group_batch_size`, to the configured laravel/ai provider. A batch
//! that fails is tried once more and then dropped without the batches that succeeded; only when
//! every batch failed is the run failed.

use serde_json::{Value, json};

use crate::config::ai::AiSuggestions;
use crate::services::ai::client::{self, AiError, Prompt};
use crate::support::php_json;

/// `RuleSuggestionAgent::instructions()`.
pub const INSTRUCTIONS: &str = include_str!("../prompts/rule_suggestions.txt");

/// `RuleSuggestionAgent::schema()`, as laravel/ai's `ObjectSchema` writes it.
#[must_use]
pub fn schema() -> Value {
    json!({
        "additionalProperties": false,
        "properties": {
            "suggestions": {
                "items": {
                    "properties": {
                        "group_key": { "type": "string" },
                        "match_field": { "enum": ["description", "creditor_name", "debtor_name"], "type": "string" },
                        "match_operator": { "enum": ["contains", "equals"], "type": "string" },
                        "match_token": { "type": "string" },
                        "category_id": { "type": "string" },
                        "new_category_name": { "type": "string" },
                        "new_category_direction": { "enum": ["inflow", "outflow"], "type": "string" },
                        "confidence": { "type": "number" },
                    },
                    "type": "object",
                    "required": ["group_key", "match_field", "match_operator", "match_token", "confidence"],
                    "additionalProperties": false,
                },
                "type": "array",
            },
        },
        "type": "object",
        "required": ["suggestions"],
    })
}

/// `generate()`: the model's raw suggestions for the groups.
///
/// # Errors
///
/// The last batch's failure, when every batch failed.
pub async fn generate(groups: &[Value], category_options: &[Value]) -> laravel::Result<Vec<Value>> {
    if groups.is_empty() {
        return Ok(Vec::new());
    }
    let batch_size = usize::try_from(laravel::config().section::<AiSuggestions>().group_batch_size)
        .unwrap_or(1)
        .max(1);
    let batches: Vec<&[Value]> = groups.chunks(batch_size).collect();

    let (mut suggestions, mut failures, mut last_error) = (Vec::new(), 0, None);
    for batch in &batches {
        match generate_batch_with_retry(batch, category_options).await {
            Ok(answered) => suggestions.extend(answered),
            Err(error) => {
                failures += 1;
                // A provider down or busy is expected, not a bug: logged, not reported. A run where
                // every batch failed still surfaces, through the run's own handler.
                if error.downcast_ref::<AiError>().is_some_and(AiError::is_transient) {
                    tracing::warn!(
                        exception = error.to_string(),
                        "AI rule-suggestion batch dropped: provider transient failure."
                    );
                    last_error = Some(error);
                } else {
                    // Reporting takes the error; the run keeps its message.
                    last_error = Some(laravel::Error::msg(error.to_string()));
                    laravel::report(error);
                }
            }
        }
    }

    match last_error {
        Some(error) if failures == batches.len() => Err(error),
        _ => Ok(suggestions),
    }
}

async fn generate_batch_with_retry(groups: &[Value], category_options: &[Value]) -> laravel::Result<Vec<Value>> {
    match generate_batch(groups, category_options).await {
        Err(_) => generate_batch(groups, category_options).await,
        answered => answered,
    }
}

/// One bounded batch: large prompts make the model skip groups silently.
async fn generate_batch(groups: &[Value], category_options: &[Value]) -> laravel::Result<Vec<Value>> {
    let text = php_json::encode_unescaped(&json!({ "transaction_groups": groups, "categories": category_options }));
    let app_config = laravel::config();
    let config = app_config.section::<AiSuggestions>();
    let schema = schema();
    let answer = client::send(&Prompt {
        instructions: INSTRUCTIONS,
        schema: Some(&schema),
        text: &text,
        provider: &config.provider,
        model: &config.model,
        timeout_seconds: client::DEFAULT_TIMEOUT_SECONDS,
    })
    .await?;

    Ok(match answer.structured.get("suggestions") {
        Some(Value::Array(suggestions)) => suggestions.clone(),
        Some(Value::Object(suggestions)) => suggestions.values().cloned().collect(),
        _ => Vec::new(),
    })
}
