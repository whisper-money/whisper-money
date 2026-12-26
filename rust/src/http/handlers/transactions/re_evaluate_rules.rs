//! `App\Http\Controllers\ReEvaluateTransactionRulesController`: running the automation rules again
//! over one transaction now, or over many on the queue.

use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::validation::InvalidInput;
use serde_json::{Map, Value, json};

use crate::jobs::{Progress, ProgressStatus, ReEvaluateTransactionRulesJob};
use crate::models::{AutomationRule, Transaction, TransactionPolicy, User};
use crate::services::automation_rules::AutomationRuleService;
use crate::services::transaction_filters::{Checker, Source, re_evaluation_filters};

/// Applies the user's rules to the transaction and answers with it as it is now, its category
/// and labels loaded, and its account when there were rules to read it with.
// @parity route:POST /transactions/{transaction}/re-evaluate-rules
pub async fn single(
    Authenticated(user): Authenticated<User>,
    mut transaction: Transaction,
) -> laravel::Result<Json<Value>> {
    user.authorize(TransactionPolicy::update, &transaction).await?;

    AutomationRuleService::default()
        .apply_rules(&mut transaction, true)
        .await?;

    let has_rules = AutomationRule::query()
        .filter(AutomationRule::user_id.eq(transaction.user_id) & AutomationRule::deleted_at.is_null())
        .exists()
        .await?;
    let mut fresh = Transaction::query().filter(Transaction::id.eq(transaction.id));
    if has_rules {
        fresh = fresh.with(Transaction::account);
    }
    let fresh = fresh
        .with((Transaction::category, Transaction::labels))
        .first()
        .await?
        .or_abort(404)?;

    Ok(Json(json!({ "data": fresh })))
}

/// What `BulkReEvaluateRulesRequest` accepted: the ticked rows, or the filters on screen, as sent.
struct BulkInput {
    transaction_ids: Option<Vec<Uuid>>,
    filters: Option<Map<String, Value>>,
}

// @parity form-request:App\Http\Requests\BulkReEvaluateRulesRequest
fn bulk_input(input: &Map<String, Value>, user: &User) -> Result<BulkInput, InvalidInput> {
    let mut errors = InvalidInput::new();
    let mut check = Checker::new(&mut errors, Source::Json);

    let transaction_ids = check
        .array("transaction_ids", input.get("transaction_ids"))
        .map(|items| {
            items
                .into_iter()
                .enumerate()
                .filter_map(|(index, item)| {
                    let field = format!("transaction_ids.{index}");
                    if !check.required_string(&field, item) {
                        return None;
                    }
                    let id = item.as_str().and_then(|id| id.parse::<Uuid>().ok());
                    if id.is_none() {
                        check.fail(&field, "Invalid transaction ID format.".to_owned());
                    }
                    id
                })
                .collect()
        });

    let filters = match input.get("filters") {
        None | Some(Value::Null) => None,
        Some(Value::Object(filters)) => {
            re_evaluation_filters(&mut check, filters, user.id);
            Some(filters.clone())
        }
        Some(Value::Array(items)) if items.is_empty() => Some(Map::new()),
        Some(_) => {
            check.fail("filters", "The filters field must be an array.".to_owned());
            None
        }
    };

    if errors.is_empty() {
        Ok(BulkInput {
            transaction_ids,
            filters,
        })
    } else {
        Err(errors)
    }
}

/// Queues the re-evaluation of the ticked rows, the filtered ones or all of them, answering with
/// the job to poll.
// @parity route:POST /transactions/re-evaluate-rules
pub async fn bulk(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Response> {
    let input: Map<String, Value> = request.parse()?;
    let BulkInput {
        transaction_ids,
        filters,
    } = bulk_input(&input, &user)?;
    let job_id = laravel::str::uuid().to_string();

    Progress {
        status: ProgressStatus::Pending,
        ..Progress::default()
    }
    .put(&ReEvaluateTransactionRulesJob::cache_key(user.id, &job_id))
    .await?;

    ReEvaluateTransactionRulesJob {
        user,
        job_id: job_id.clone(),
        transaction_ids,
        filters,
    }
    .dispatch()
    .await?;

    Ok((StatusCode::ACCEPTED, Json(json!({ "job_id": job_id }))).into_response())
}

/// The progress of a re-evaluation.
// @parity route:GET /transactions/re-evaluate-rules/status/{jobId}
pub async fn status(Authenticated(user): Authenticated<User>, Params(job_id): Params<String>) -> Response {
    progress_response(Progress::get(&ReEvaluateTransactionRulesJob::cache_key(user.id, &job_id)).await)
}

/// A job's progress, or a `404` once it is gone.
pub fn progress_response(progress: Option<Progress>) -> Response {
    match progress {
        Some(progress) => Json(progress).into_response(),
        None => (StatusCode::NOT_FOUND, Json(json!({ "message": "Job not found." }))).into_response(),
    }
}
