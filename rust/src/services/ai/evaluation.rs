//! `App\Services\Ai\Evaluation`: scores the categorization backends against the categories users
//! picked by hand. Reads only: nothing an evaluation does is written back.

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use indexmap::IndexMap;
use laravel::db::{self, col};
use laravel::str::Uuid;
use laravel::time::ToSpan;
use serde::Deserialize;
use serde_json::Value;

use super::backend::BackendError;
use super::catalog::CategoryCatalog;
use super::client::AiError;
use super::usage::{self, Tokens};
use super::{gemini, jev};
use crate::config::ai::AiCategorization;
use crate::enums::CategorySource;
use crate::models::concerns::SoftDeletes;
use crate::models::{AiConsent, Transaction};
use crate::parity;
use crate::support::loose_casts;

/// How many tries a chunk gets, the first included.
const MAX_ATTEMPTS: u32 = 3;

/// A backend an evaluation runs: `--backend` names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Candidate {
    /// Gemini, on `ai_categorization.model` or the `--gemini-model` given.
    Gemini {
        model: String,
    },
    Jev,
}

impl Candidate {
    /// `BACKENDS`: the names `--backend` takes, the default order.
    pub const NAMES: [&'static str; 2] = ["gemini", "jev"];

    /// The backend `name` names, Gemini on `gemini_model`.
    #[must_use]
    pub fn parse(name: &str, gemini_model: &str) -> Option<Self> {
        match name {
            "gemini" => Some(Self::Gemini {
                model: gemini_model.to_owned(),
            }),
            "jev" => Some(Self::Jev),
            _ => None,
        }
    }

    #[must_use]
    pub fn name(&self) -> &'static str {
        match self {
            Self::Gemini { .. } => "gemini",
            Self::Jev => "jev",
        }
    }

    /// `CategorizationBackend::model()`.
    #[must_use]
    pub fn model(&self) -> String {
        match self {
            Self::Gemini { model } => model.clone(),
            Self::Jev => jev::model(),
        }
    }

    async fn categorize(&self, chunk: &[Transaction], catalog: &CategoryCatalog) -> Result<Vec<Value>, BackendError> {
        match self {
            Self::Gemini { model } => gemini::categorize_with(chunk, catalog, model)
                .await
                .map_err(BackendError::Failed),
            Self::Jev => jev::categorize(chunk, catalog).await,
        }
    }
}

/// `EvaluationGroup`: one user's sampled transactions, with the catalog they're categorized against.
pub struct Group {
    pub user_id: Uuid,
    pub catalog: CategoryCatalog,
    pub transactions: Vec<Transaction>,
}

/// One answer: the category the backend placed a transaction in (`None`: none fits), how sure it
/// was and whether it read the merchant as unambiguous.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Prediction {
    pub category_id: Option<Uuid>,
    pub confidence: f64,
    pub merchant_unambiguous: bool,
}

/// How many predictions gave a category and how many of those were the one the user picked.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tally {
    pub count: usize,
    pub correct: usize,
}

/// `BackendRun`: what one backend answered for the sample, and what it cost.
#[derive(Debug)]
pub struct BackendRun {
    pub backend: &'static str,
    pub model: String,
    pub predictions: HashMap<Uuid, Prediction>,
    /// The transactions still unanswered after the last try.
    pub failed: Vec<Uuid>,
    /// Why each failed try failed.
    pub errors: Vec<String>,
    pub call_seconds: Vec<f64>,
    pub retries: usize,
    pub tokens: Tokens,
}

/// A model's price, in USD per million tokens.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
pub struct Price {
    pub input: f64,
    pub output: f64,
}

/// `ai_categorization.pricing`: Gemini bills thinking tokens as output, Jev bills input only. A
/// model missing here is priced as unknown.
// @parity config:ai_categorization.pricing
const PRICING: [(&str, Price); 5] = [
    (
        "gemini-2.5-flash-lite",
        Price {
            input: 0.10,
            output: 0.40,
        },
    ),
    (
        "gemini-2.5-flash",
        Price {
            input: 0.30,
            output: 2.50,
        },
    ),
    (
        "gemini-3.5-flash",
        Price {
            input: 1.50,
            output: 9.00,
        },
    ),
    (
        "jev-latest",
        Price {
            input: 0.042,
            output: 0.0,
        },
    ),
    (
        "jev-1.13.0",
        Price {
            input: 0.042,
            output: 0.0,
        },
    ),
];

impl BackendRun {
    fn new(backend: &'static str, model: String) -> Self {
        Self {
            backend,
            model,
            predictions: HashMap::new(),
            failed: Vec::new(),
            errors: Vec::new(),
            call_seconds: Vec::new(),
            retries: 0,
            tokens: Tokens::default(),
        }
    }

    /// `renderErrors()`: each distinct failure, in the order first seen, and how often it happened.
    #[must_use]
    pub fn error_counts(&self) -> IndexMap<&str, usize> {
        let mut counts = IndexMap::new();
        for error in &self.errors {
            *counts.entry(error.as_str()).or_default() += 1;
        }

        counts
    }

    /// The transactions sent: answered or given up on.
    #[must_use]
    pub fn sent(&self) -> usize {
        self.predictions.len() + self.failed.len()
    }

    /// `tally()`: over the predictions that gave a category and pass `filter`.
    #[must_use]
    pub fn tally(&self, expected: &HashMap<Uuid, Uuid>, filter: impl Fn(&Prediction) -> bool) -> Tally {
        self.predictions
            .iter()
            .filter(|(_, prediction)| prediction.category_id.is_some() && filter(prediction))
            .fold(Tally::default(), |tally, (id, prediction)| Tally {
                count: tally.count + 1,
                correct: tally.correct + usize::from(prediction.category_id == expected.get(id).copied()),
            })
    }

    /// `cost()`: in USD, `None` when the model has no price.
    ///
    /// # Errors
    ///
    /// Fails when a PHP test's pricing override doesn't deserialize.
    pub async fn cost(&self) -> laravel::Result<Option<f64>> {
        let pricing: HashMap<String, Price> = parity::config("ai_categorization.pricing", || {
            PRICING
                .iter()
                .map(|(model, price)| ((*model).to_owned(), *price))
                .collect()
        })
        .await?;

        #[allow(clippy::cast_precision_loss, reason = "token counts")]
        Ok(pricing.get(&self.model).map(|price| {
            (self.tokens.input as f64 * price.input + self.tokens.output as f64 * price.output) / 1_000_000.0
        }))
    }

    /// `latency()`: the call time at `percentile` (nearest rank), 0 with no call.
    #[must_use]
    pub fn latency(&self, percentile: f64) -> f64 {
        let mut seconds = self.call_seconds.clone();
        seconds.sort_by(f64::total_cmp);
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            clippy::cast_precision_loss,
            reason = "a rank within the list"
        )]
        let rank = ((percentile * seconds.len() as f64).ceil() as usize).saturating_sub(1);

        seconds.get(rank).copied().unwrap_or(0.0)
    }
}

/// `sample()`: up to `size` hand-categorized transactions, `per_user` at most from one user, one
/// per description, drawn in MySQL's `RAND(seed)` order from the users with an active AI consent
/// (only `user_id`'s, when given). A transaction whose category the catalog can't name is left out.
///
/// # Errors
///
/// Fails when the transactions or the catalogs can't be read.
pub async fn sample(size: usize, per_user: usize, seed: i64, user_id: Option<Uuid>) -> laravel::Result<Vec<Group>> {
    let consenting = db::table("ai_consents")
        .select(["user_id"])
        .filter(AiConsent::active(AiConsent::SCOPE_FINANCE).await?)
        .filter(db::raw!(
            "EXISTS(SELECT 1 FROM users WHERE users.id = ai_consents.user_id AND users.deleted_at IS NULL)"
        ));
    let mut candidates = db::table("transactions")
        .select([db::raw!("MIN(id)").alias("id"), col("user_id").into()])
        .filter(col("category_source").eq(CategorySource::Manual))
        .filter(col("category_id").is_not_null())
        .filter(col("description").is_not_null())
        .filter(col("description").ne(""))
        .filter(col("user_id").is_in(consenting))
        .filter(col("deleted_at").is_null())
        .group_by(["user_id", "description"])
        .order_by(db::raw!("RAND({seed})"));
    if let Some(user_id) = user_id {
        candidates = candidates.filter(col("user_id").eq(user_id));
    }
    let candidates: Vec<(Uuid, Uuid)> = candidates.get::<(Uuid, Uuid)>().await?;

    let ids = cap_per_user(&candidates, size, per_user);
    let transactions = Transaction::query()
        .filter(Transaction::id.is_in(&ids) & Transaction::not_deleted())
        .order_by(Transaction::id)
        .get()
        .await?;

    let mut groups: Vec<Group> = Vec::new();
    for transaction in transactions {
        match groups.iter_mut().find(|group| group.user_id == transaction.user_id) {
            Some(group) => group.transactions.push(transaction),
            None => groups.push(Group {
                user_id: transaction.user_id,
                catalog: CategoryCatalog::for_user(transaction.user_id).await?,
                transactions: vec![transaction],
            }),
        }
    }
    for group in &mut groups {
        let catalog = &group.catalog;
        group.transactions.retain(|transaction| {
            transaction
                .category_id
                .is_some_and(|category_id| catalog.path_for_category_id(category_id).is_some())
        });
    }
    groups.retain(|group| !group.transactions.is_empty());

    Ok(groups)
}

/// `capPerUser()`: the candidates in order, until `size`, skipping a user's beyond `per_user`.
fn cap_per_user(candidates: &[(Uuid, Uuid)], size: usize, per_user: usize) -> Vec<Uuid> {
    let mut taken: HashMap<Uuid, usize> = HashMap::new();
    let mut ids = Vec::new();
    for (id, user_id) in candidates {
        if ids.len() >= size {
            break;
        }
        let count = taken.entry(*user_id).or_default();
        if *count < per_user {
            *count += 1;
            ids.push(*id);
        }
    }

    ids
}

/// `run()`: every group through `candidate`, `ai_categorization.group_batch_size` transactions a
/// call; `on_chunk` hears how many each call covered.
pub async fn run(candidate: &Candidate, groups: &[Group], mut on_chunk: impl FnMut(usize)) -> BackendRun {
    let batch_size = usize::try_from(laravel::config().section::<AiCategorization>().group_batch_size)
        .unwrap_or(1)
        .max(1);
    let mut run = BackendRun::new(candidate.name(), candidate.model());

    let ((), tokens) = usage::measure(async {
        for group in groups {
            for chunk in group.transactions.chunks(batch_size) {
                run_chunk(&mut run, candidate, &group.catalog, chunk).await;
                on_chunk(chunk.len());
            }
        }
    })
    .await;
    run.tokens = tokens;

    run
}

/// `runChunk()`: a chunk tried up to three times, waiting `2^attempt` seconds between tries; what a
/// call that got through left out found no category.
async fn run_chunk(run: &mut BackendRun, candidate: &Candidate, catalog: &CategoryCatalog, chunk: &[Transaction]) {
    let mut pending: Vec<Transaction> = chunk.to_vec();
    for attempt in 1..=MAX_ATTEMPTS {
        let started = Instant::now();
        let (results, error) = match candidate.categorize(&pending, catalog).await {
            Ok(results) => (results, None),
            Err(BackendError::Transient { message, results }) => (results, Some(message)),
            Err(BackendError::Failed(error)) => (Vec::new(), Some(failure(&error))),
        };
        run.call_seconds.push(started.elapsed().as_secs_f64());
        pending = record(run, catalog, pending, &results);

        let Some(error) = error.filter(|_| !pending.is_empty()) else {
            break;
        };
        run.errors.push(error);
        if attempt == MAX_ATTEMPTS {
            run.failed.extend(pending.iter().map(|transaction| transaction.id));
            return;
        }
        run.retries += 1;
        laravel::task::sleep(2_i64.pow(attempt).seconds()).await;
    }

    for transaction in pending {
        run.predictions.insert(
            transaction.id,
            Prediction {
                category_id: None,
                confidence: 0.0,
                merchant_unambiguous: false,
            },
        );
    }
}

/// `attempt()`'s account of a call that failed for good: the exception's class, then its message.
fn failure(error: &laravel::Error) -> String {
    error
        .downcast_ref::<AiError>()
        .map_or_else(|| error.to_string(), |ai| format!("{}: {ai}", ai.stored_class()))
}

/// `record()`: the answers for pending transactions, as predictions; the transactions still
/// unanswered.
fn record(
    run: &mut BackendRun,
    catalog: &CategoryCatalog,
    pending: Vec<Transaction>,
    results: &[Value],
) -> Vec<Transaction> {
    let pending_ids: HashSet<String> = pending.iter().map(|transaction| transaction.id.to_string()).collect();
    for result in results {
        let reference = result.get("ref").and_then(loose_casts::string).unwrap_or_default();
        let Some(id) = pending_ids.get(&reference).and_then(|id| id.parse::<Uuid>().ok()) else {
            continue;
        };
        let index = result
            .get("category_index")
            .filter(|index| !index.is_null())
            .map(loose_casts::int);
        run.predictions.insert(
            id,
            Prediction {
                category_id: catalog.category_id_for_index(index),
                confidence: result.get("confidence").map_or(0.0, loose_casts::float),
                merchant_unambiguous: result.get("merchant_unambiguous").is_some_and(loose_casts::bool),
            },
        );
    }

    pending
        .into_iter()
        .filter(|transaction| !run.predictions.contains_key(&transaction.id))
        .collect()
}
