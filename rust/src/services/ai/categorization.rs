//! Tier 1 of the AI categorization (`App\Services\Ai\CategorizeTransactions`): the model places each
//! transaction in one of the user's leaf categories, and the category is applied when the model is
//! sure enough. [`run`] (`AiCategorizer`) then lets tier 2, the rule learner, learn from what it
//! placed; [`backfill`] runs that over everything a user left uncategorized.
//!
//! Each transaction goes to TypeSafe AI's Jev with probability `ai_categorization.jev_ratio` (once
//! there is a key), and to the configured laravel/ai provider otherwise, both in chunks of
//! `ai_categorization.group_batch_size`. A chunk that fails is tried once more; one that still
//! fails is dropped: when the provider was down or busy a retry of the user's pending transactions
//! is queued, any other failure is reported.

use std::str::FromStr;

use laravel::lottery::Lottery;
use laravel::model::update;
use laravel::numeric::Decimal;
use laravel::str::Uuid;
use serde_json::{Value, json};

use super::catalog::CategoryCatalog;
use super::client::{self, AiError, Prompt};
use super::jev;
use super::rule_learner::RuleLearner;
use crate::config::ai::{AiCategorization, TypeSafe};
use crate::enums::CategorySource;
use crate::events::TransactionUpdated;
use crate::jobs::ai::RetryTransientAiCategorizationJob;
use crate::models::concerns::SoftDeletes;
use crate::models::{Transaction, User};
use crate::support::{money, php_value};

/// `TransactionCategorizationAgent::instructions()`.
pub const INSTRUCTIONS: &str = include_str!("prompts/transaction_categorization.txt");

/// `App\Services\Ai\CategorizationOutcome`: the category the model chose for a transaction (resolved
/// to a real id), how sure it was, whether the merchant is safe to turn into a rule, and whether the
/// category was applied (it cleared the label bar).
#[derive(Clone, Debug)]
pub struct CategorizationOutcome {
    pub transaction: Transaction,
    pub category_id: Uuid,
    pub confidence: f64,
    pub merchant_unambiguous: bool,
    pub applied: bool,
}

/// Why a backend got no answer for a chunk.
#[derive(Debug)]
pub enum BackendError {
    /// Some requests failed transiently after their last try: the answers that did come back
    /// (`TransientCategorizationException`). Never tried again in place, as those were billed.
    Transient { message: String, results: Vec<Value> },
    /// Any other failure: a provider down or busy (laravel/ai's `FailoverableException` and
    /// `ConnectionException`) or a bug.
    Failed(laravel::Error),
}

impl BackendError {
    /// Whether the chunk's transactions are worth a deferred retry rather than a report.
    fn is_transient(&self) -> bool {
        match self {
            Self::Transient { .. } => true,
            Self::Failed(error) => error.downcast_ref::<AiError>().is_some_and(AiError::is_transient),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Backend {
    Gemini,
    Jev,
}

impl Backend {
    /// The raw answers for the transactions of `chunk` the model placed.
    async fn categorize(self, chunk: &[Transaction], catalog: &CategoryCatalog) -> Result<Vec<Value>, BackendError> {
        match self {
            Self::Gemini => gemini(chunk, catalog).await.map_err(BackendError::Failed),
            Self::Jev => jev::categorize(chunk, catalog).await,
        }
    }

    /// What the transactions it categorizes record as `ai_model`.
    fn model(self) -> String {
        match self {
            Self::Gemini => laravel::config().section::<AiCategorization>().model.clone(),
            Self::Jev => jev::model(),
        }
    }
}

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

/// `GeminiCategorizationBackend::categorize()`: the whole chunk in one structured prompt to the
/// configured provider.
async fn gemini(chunk: &[Transaction], catalog: &CategoryCatalog) -> laravel::Result<Vec<Value>> {
    let transactions: Vec<Value> = chunk
        .iter()
        .map(|transaction| {
            json!({
                "ref": transaction.id,
                "text": transaction.description,
                "amount": money::to_major(transaction.amount, &transaction.currency_code),
                "direction": if transaction.amount < 0 { "outflow" } else { "inflow" },
                "creditor_name": transaction.creditor_name,
                "debtor_name": transaction.debtor_name,
            })
        })
        .collect();
    // `JSON_UNESCAPED_UNICODE | JSON_UNESCAPED_SLASHES`: as serde writes it.
    let text = serde_json::to_string(&json!({ "transactions": transactions, "categories": catalog.options() }))?;
    let config = laravel::config().section::<AiCategorization>().clone();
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

    Ok(match answer.structured.get("results") {
        Some(Value::Array(results)) => results.clone(),
        Some(Value::Object(results)) => results.values().cloned().collect(),
        _ => Vec::new(),
    })
}

/// `CategorizeTransactions::forTransactions()`: records the model's suggestion on each transaction
/// it placed, applying the category when it clears `ai_categorization.label_confidence`.
///
/// # Errors
///
/// Fails when the catalog can't be read or a suggestion written. A backend's failure only drops
/// its chunk.
pub async fn for_transactions(
    user: &User,
    transactions: Vec<Transaction>,
) -> laravel::Result<Vec<CategorizationOutcome>> {
    if transactions.is_empty() {
        return Ok(Vec::new());
    }
    let catalog = CategoryCatalog::for_user(user.id).await?;
    if catalog.is_empty() {
        return Ok(Vec::new());
    }

    let label_bar = laravel::config().section::<AiCategorization>().label_confidence;
    let mut by_ref = transactions.clone();
    let mut outcomes = Vec::new();
    for (backend, routed) in routes(transactions).await? {
        let model = backend.model();
        for result in resolve(user, &routed, &catalog, backend).await? {
            if let Some(outcome) = outcome(&result, &mut by_ref, &catalog, label_bar, &model).await? {
                outcomes.push(outcome);
            }
        }
    }

    Ok(outcomes)
}

/// Splits the transactions between Jev and the default provider: each goes to Jev with probability
/// `jev_ratio`, which counts only once there is a key.
async fn routes(transactions: Vec<Transaction>) -> laravel::Result<Vec<(Backend, Vec<Transaction>)>> {
    let ratio = if TypeSafe::enabled().await? {
        laravel::config().section::<AiCategorization>().jev_ratio
    } else {
        0.0
    };
    let odds = odds(ratio.min(1.0));
    let (jev, gemini): (Vec<Transaction>, Vec<Transaction>) =
        transactions.into_iter().partition(|_| ratio > 0.0 && odds.draw());

    Ok([(Backend::Jev, jev), (Backend::Gemini, gemini)]
        .into_iter()
        .filter(|(_, routed)| !routed.is_empty())
        .collect())
}

/// `Lottery::odds($chance)` for a chance between 0 and 1, to a millionth.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a chance between 0 and 1, scaled"
)]
fn odds(chance: f64) -> Lottery {
    const OUT_OF: u32 = 1_000_000;

    Lottery::odds((chance.max(0.0) * f64::from(OUT_OF)).round() as u32, OUT_OF)
}

/// Records one answer on its transaction, `None` when it names no transaction of the batch or no
/// category of the catalog.
async fn outcome(
    result: &Value,
    batch: &mut [Transaction],
    catalog: &CategoryCatalog,
    label_bar: f64,
    model: &str,
) -> laravel::Result<Option<CategorizationOutcome>> {
    if !result.is_object() {
        return Ok(None);
    }
    let reference = php_value::string(&result["ref"]).unwrap_or_default();
    let index = (!result["category_index"].is_null()).then(|| php_value::int(&result["category_index"]));
    let (Some(transaction), Some(category_id)) = (
        batch
            .iter_mut()
            .find(|transaction| transaction.id.to_string() == reference),
        catalog.category_id_for_index(index),
    ) else {
        return Ok(None);
    };

    let confidence = confidence(result, transaction, model);
    let applied = confidence >= label_bar;
    record(transaction, category_id, confidence, applied, model).await?;

    Ok(Some(CategorizationOutcome {
        transaction: transaction.clone(),
        category_id,
        confidence,
        merchant_unambiguous: php_value::bool(&result["merchant_unambiguous"]),
        applied,
    }))
}

/// The answer's confidence, zero when it is off the 0..1 scale: a percentage-style 200 once
/// overflowed the column and killed a backfill, and pulling it to 1.0 would clear both bars and
/// teach a permanent rule off a malformed answer.
fn confidence(result: &Value, transaction: &Transaction, model: &str) -> f64 {
    let confidence = php_value::float(&result["confidence"]);
    if (0.0..=1.0).contains(&confidence) {
        return confidence;
    }

    tracing::warn!(
        transaction_id = %transaction.id,
        confidence,
        model,
        "AI categorization returned an out-of-range confidence"
    );

    0.0
}

/// Keeps the suggestion whether or not it clears the label bar, and applies the category when it
/// does.
async fn record(
    transaction: &mut Transaction,
    category_id: Uuid,
    confidence: f64,
    applied: bool,
    model: &str,
) -> laravel::Result<()> {
    let before = transaction.clone();
    let ai_confidence =
        Decimal::from_str(&confidence.to_string()).map_err(|error| laravel::Error::msg(error.to_string()))?;
    let now = laravel::now().timestamp();
    if applied {
        update!(transaction {
            ai_suggested_category_id: Some(category_id),
            ai_confidence: Some(ai_confidence),
            ai_suggested_category_at: Some(now),
            ai_model: Some(model.to_owned()),
            category_id: Some(category_id),
            category_source: Some(CategorySource::Ai),
        })
        .await?;
    } else {
        update!(transaction {
            ai_suggested_category_id: Some(category_id),
            ai_confidence: Some(ai_confidence),
            ai_suggested_category_at: Some(now),
            ai_model: Some(model.to_owned()),
        })
        .await?;
    }

    let changed = changed_columns(&before, transaction);
    if !changed.is_empty() {
        TransactionUpdated {
            transaction: transaction.clone(),
            changed,
        }
        .dispatch()
        .await?;
    }

    Ok(())
}

fn changed_columns(before: &Transaction, after: &Transaction) -> Vec<String> {
    [
        ("category_id", before.category_id != after.category_id),
        ("category_source", before.category_source != after.category_source),
        ("ai_confidence", before.ai_confidence != after.ai_confidence),
        (
            "ai_suggested_category_id",
            before.ai_suggested_category_id != after.ai_suggested_category_id,
        ),
        (
            "ai_suggested_category_at",
            before.ai_suggested_category_at != after.ai_suggested_category_at,
        ),
        ("ai_model", before.ai_model != after.ai_model),
        ("updated_at", before.updated_at != after.updated_at),
    ]
    .into_iter()
    .filter(|(_, changed)| *changed)
    .map(|(column, _)| column.to_owned())
    .collect()
}

/// Sends the transactions to `backend` in chunks and merges the answers. A chunk that fails is
/// dropped without the ones that succeeded; a transient failure keeps whatever answers came back
/// and queues a retry of the user's pending transactions, any other is reported.
async fn resolve(
    user: &User,
    transactions: &[Transaction],
    catalog: &CategoryCatalog,
    backend: Backend,
) -> laravel::Result<Vec<Value>> {
    let batch_size = usize::try_from(laravel::config().section::<AiCategorization>().group_batch_size)
        .unwrap_or(1)
        .max(1);
    let mut results = Vec::new();

    for chunk in transactions.chunks(batch_size) {
        match resolve_chunk_with_retry(chunk, catalog, backend).await {
            Ok(answered) => results.extend(answered),
            Err(error) if error.is_transient() => {
                let message = match error {
                    BackendError::Transient {
                        message,
                        results: answered,
                    } => {
                        results.extend(answered);
                        message
                    }
                    BackendError::Failed(error) => error.to_string(),
                };
                tracing::warn!(
                    exception = message,
                    "AI categorization chunk dropped: provider transient failure."
                );
                RetryTransientAiCategorizationJob::dispatch_for(user.clone()).await?;
            }
            Err(BackendError::Failed(error)) => laravel::report(error),
            Err(BackendError::Transient { .. }) => unreachable!("a transient failure is handled above"),
        }
    }

    Ok(results)
}

/// A partial transient failure isn't tried again in place: its answers already came back (and were
/// billed), and the deferred retry picks up the rest.
async fn resolve_chunk_with_retry(
    chunk: &[Transaction],
    catalog: &CategoryCatalog,
    backend: Backend,
) -> Result<Vec<Value>, BackendError> {
    match backend.categorize(chunk, catalog).await {
        Err(BackendError::Failed(_)) => backend.categorize(chunk, catalog).await,
        first => first,
    }
}

/// `AiCategorizer::run()`: categorizes the transactions, then lets the rule learner learn from what
/// the model placed.
///
/// # Errors
///
/// Fails when a suggestion or a learned rule can't be written.
pub async fn run(user: &User, transactions: Vec<Transaction>) -> laravel::Result<Vec<CategorizationOutcome>> {
    let mut outcomes = for_transactions(user, transactions).await?;
    let mut learner = RuleLearner::default();
    for outcome in &mut outcomes {
        learner.learn(outcome).await?;
    }

    Ok(outcomes)
}

/// How far a [`backfill`] got.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BackfillProgress {
    pub processed: usize,
    pub total: usize,
    pub applied: usize,
}

/// Where a [`backfill`] reports its progress, after each chunk and once before the first.
pub trait ProgressSink {
    fn report(&mut self, progress: BackfillProgress) -> impl Future<Output = laravel::Result<()>> + Send;
}

impl ProgressSink for () {
    async fn report(&mut self, _progress: BackfillProgress) -> laravel::Result<()> {
        Ok(())
    }
}

/// `AiCategorizer::backfill()`: [`run`] over every transaction the user left uncategorized (only
/// those of `import_id` when given), the most recent first, in chunks of `group_batch_size`. The
/// ids are taken once, so a transaction left blank below the label bar is never sent twice.
///
/// # Errors
///
/// Fails when the transactions can't be read, or a chunk's results written or reported.
pub async fn backfill(
    user: &User,
    progress: &mut impl ProgressSink,
    import_id: Option<Uuid>,
) -> laravel::Result<BackfillProgress> {
    let mut pending =
        Transaction::user_id.eq(user.id) & Transaction::not_deleted() & Transaction::pending_ai_categorization();
    if let Some(import_id) = import_id {
        pending &= Transaction::import_id.eq(import_id);
    }
    let pending_ids: Vec<Uuid> = Transaction::query()
        .filter(pending)
        .order_by(Transaction::transaction_date.desc())
        .order_by(Transaction::id.desc())
        .pluck(Transaction::id)
        .await?;

    let mut reached = BackfillProgress {
        total: pending_ids.len(),
        ..BackfillProgress::default()
    };
    progress.report(reached).await?;

    let batch_size = usize::try_from(laravel::config().section::<AiCategorization>().group_batch_size)
        .unwrap_or(1)
        .max(1);
    for chunk_ids in pending_ids.chunks(batch_size) {
        let chunk = Transaction::query()
            .filter(Transaction::id.is_in(chunk_ids.to_vec()) & Transaction::not_deleted())
            .order_by(Transaction::id)
            .get()
            .await?;
        let outcomes = run(user, chunk).await?;
        reached.applied += outcomes.iter().filter(|outcome| outcome.applied).count();
        reached.processed += chunk_ids.len();
        progress.report(reached).await?;
    }

    Ok(reached)
}
