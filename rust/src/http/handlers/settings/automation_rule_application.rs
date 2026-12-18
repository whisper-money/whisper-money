//! `App\Http\Controllers\Settings\AutomationRuleApplicationController`: the preview of what a rule
//! matches among the transactions already recorded, and applying it to them.

use std::collections::HashSet;

use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::validation::InvalidInput;
use serde_json::{Map, Value, json};

use crate::http::handlers::transactions::re_evaluate_rules::progress_response;
use crate::jobs::{ApplySingleAutomationRuleJob, Progress, ProgressStatus};
use crate::models::concerns::SoftDeletes;
use crate::models::{Account, AutomationRule, AutomationRulePolicy, Transaction, User};
use crate::services::automation_rules::applier::{self, SYNC_THRESHOLD};
use crate::services::transaction_filters::{Checker, Source};

const PER_PAGE_DEFAULT: i64 = 50;
const PER_PAGE_MAX: i64 = 100;

/// The preview's query string, read as PHP's `boolean()` and `integer()` do.
#[laravel::query]
struct MatchesQuery {
    only_uncategorized: Option<Value>,
    offset: Option<Value>,
    per_page: Option<Value>,
}

/// A page of the transactions the rule matches, newest first, with how many there are in all.
// @parity route:GET /settings/automation-rules/{automationRule}/matches
pub async fn matches(
    Authenticated(user): Authenticated<User>,
    rule: AutomationRule,
    request: Request,
) -> laravel::Result<Json<Value>> {
    user.authorize(AutomationRulePolicy::update, &rule).await?;
    let query: MatchesQuery = request.query().await?;
    let only_uncategorized = boolean(query.only_uncategorized.as_ref(), true);
    let offset = usize::try_from(integer(query.offset.as_ref(), 0).max(0))?;
    let per_page = usize::try_from(integer(query.per_page.as_ref(), PER_PAGE_DEFAULT).clamp(1, PER_PAGE_MAX))?;

    let rule = applier::loaded(rule).await?;
    let matching = applier::matching_ids(&rule, only_uncategorized, None).await?;
    let page_ids: Vec<Uuid> = matching.iter().skip(offset).take(per_page).copied().collect();

    let mut transactions = Transaction::query()
        .filter(Transaction::id.is_in(page_ids.clone()) & Transaction::not_deleted())
        .with((
            Transaction::account.with(Account::bank),
            Transaction::category,
            Transaction::labels,
        ))
        .get()
        .await?;
    let found = transactions.len();
    let ordered: Vec<Transaction> = page_ids
        .iter()
        .filter_map(|id| {
            let at = transactions.iter().position(|transaction| transaction.id == *id)?;
            Some(transactions.swap_remove(at))
        })
        .collect();

    let next_offset = offset + found;
    // Only the first page carries it: infinite scroll keeps the value.
    let other_category_count = if only_uncategorized && offset == 0 {
        other_category_count(&rule).await?
    } else {
        0
    };

    Ok(Json(json!({
        "data": ordered,
        "total": matching.len(),
        "next_offset": (next_offset < matching.len()).then_some(next_offset),
        "other_category_count": other_category_count,
    })))
}

/// How many matches "only uncategorized" hides because they sit in another category than the
/// rule's, so a rule meant to fix wrong categories never shows "0 matches" without saying why.
async fn other_category_count(rule: &crate::services::automation_rules::Rule) -> laravel::Result<u64> {
    let Some(category_id) = rule.rule.action_category_id else {
        return Ok(0);
    };

    let mut count = 0;
    for ids in applier::matching_ids(rule, false, None).await?.chunks(1000) {
        count += Transaction::query()
            .filter(
                Transaction::id.is_in(ids.to_vec())
                    & Transaction::not_deleted()
                    & Transaction::category_id.is_not_null()
                    & !Transaction::category_id.eq(category_id),
            )
            .count()
            .await?;
    }

    Ok(count)
}

/// What `ApplyAutomationRuleRequest` accepted.
// @parity form-request:App\Http\Requests\Settings\ApplyAutomationRuleRequest
fn apply_input(input: &Map<String, Value>) -> Result<(bool, HashSet<Uuid>), InvalidInput> {
    let mut errors = InvalidInput::new();
    let mut check = Checker::new(&mut errors, Source::Json);

    let only_uncategorized = match input.get("only_uncategorized") {
        None | Some(Value::Null) => true,
        Some(value) => match value {
            Value::Bool(flag) => *flag,
            Value::Number(number) if number.as_i64() == Some(1) => true,
            Value::Number(number) if number.as_i64() == Some(0) => false,
            Value::String(text) if text == "1" => true,
            Value::String(text) if text == "0" => false,
            _ => {
                check.fail(
                    "only_uncategorized",
                    "The only uncategorized field must be true or false.".to_owned(),
                );
                false
            }
        },
    };

    let mut excluded = HashSet::new();
    if let Some(value) = input.get("excluded_ids") {
        let items = check.array("excluded_ids", Some(value)).unwrap_or_default();
        if items.len() > 10_000 {
            check.fail(
                "excluded_ids",
                "The excluded ids field must not have more than 10000 items.".to_owned(),
            );
        }
        for (index, item) in items.into_iter().enumerate() {
            let field = format!("excluded_ids.{index}");
            match item.as_str().and_then(|id| id.parse::<Uuid>().ok()) {
                Some(id) => {
                    excluded.insert(id);
                }
                None => check.fail(&field, format!("The {field} field must be a valid UUID.")),
            }
        }
    }

    if errors.is_empty() {
        Ok((only_uncategorized, excluded))
    } else {
        Err(errors)
    }
}

/// Applies the rule to every transaction it matches but the ones unticked in the preview
/// (`excluded_ids`): inline up to [`SYNC_THRESHOLD`] matches, otherwise on the queue, answering
/// with the job to poll.
// @parity route:POST /settings/automation-rules/{automationRule}/apply
pub async fn apply(
    Authenticated(user): Authenticated<User>,
    rule: AutomationRule,
    request: Request,
) -> laravel::Result<Response> {
    let input: Map<String, Value> = request.parse()?;
    let (only_uncategorized, excluded) = apply_input(&input)?;
    user.authorize(AutomationRulePolicy::update, &rule).await?;

    let rule = applier::loaded(rule).await?;
    let ids: Vec<Uuid> = applier::matching_ids(&rule, only_uncategorized, None)
        .await?
        .into_iter()
        .filter(|id| !excluded.contains(id))
        .collect();
    let total = ids.len();

    if total == 0 {
        return Ok(Json(
            json!({ "status": ProgressStatus::Done, "processed": 0, "total": 0, "applied": 0, "updated": 0 }),
        )
        .into_response());
    }
    if total <= SYNC_THRESHOLD {
        let (applied, updated) = applier::apply_now(&rule, &ids, only_uncategorized, None).await?;
        return Ok(Json(json!({
            "status": ProgressStatus::Done,
            "processed": applied,
            "total": total,
            "applied": applied,
            "updated": updated,
        }))
        .into_response());
    }

    let job_id = applier::queue(rule.rule, ids, only_uncategorized, None).await?;

    Ok((StatusCode::ACCEPTED, Json(json!({ "job_id": job_id, "total": total }))).into_response())
}

/// The progress of a queued apply.
// @parity route:GET /settings/automation-rules/apply/status/{jobId}
pub async fn status(Authenticated(user): Authenticated<User>, Params(job_id): Params<String>) -> Response {
    progress_response(Progress::get(&ApplySingleAutomationRuleJob::cache_key(user.id, &job_id)).await)
}

/// `$request->boolean()`: `1`, `true`, `on` and `yes` are true, anything else sent false.
fn boolean(value: Option<&Value>, default: bool) -> bool {
    match value {
        None => default,
        Some(Value::Bool(flag)) => *flag,
        Some(Value::String(text)) => matches!(text.to_lowercase().trim(), "1" | "true" | "on" | "yes"),
        Some(Value::Number(number)) => number.as_i64() == Some(1),
        Some(_) => false,
    }
}

/// `$request->integer()`: `intval()` of the value, its leading digits.
fn integer(value: Option<&Value>, default: i64) -> i64 {
    let Some(value) = value else {
        return default;
    };
    let text = match value {
        Value::String(text) => text.trim_start().to_owned(),
        Value::Number(number) => number.to_string(),
        Value::Bool(flag) => i64::from(*flag).to_string(),
        _ => return 0,
    };
    let sign_len = usize::from(text.starts_with(['+', '-']));
    let digits = text[sign_len..].bytes().take_while(u8::is_ascii_digit).count();

    text[..sign_len + digits].parse().unwrap_or(0)
}
