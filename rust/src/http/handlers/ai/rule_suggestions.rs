//! `RuleSuggestionController`: the review of the rules the AI suggests, during onboarding (where
//! accepting files the transactions right away) and after.

use std::collections::HashMap;

use indexmap::IndexMap;
use laravel::db::{self, col};
use laravel::model::create;
use laravel::prelude::*;
use laravel::str::Uuid;
use serde_json::{Map, Value, json};

use crate::config::ai::AiSuggestions;
use crate::enums::{CategoryCashflowDirection, RuleSuggestionStatus, SuggestionRunStatus};
use crate::jobs::ai::GenerateRuleSuggestionsJob;
use crate::models::{RuleSuggestion, SuggestionRun, User, php_date};
use crate::rules::{RawInput, filled, laravel_uuid, php_loosely_equal, trimmed_object};
use crate::services::ai::matcher::{self, Field, Operator, TokenCondition};
use crate::services::ai::rule_suggestions::apply::{self, AcceptedGroup, CategoryTarget};
use crate::services::ai::rule_suggestions::availability;
use crate::support::php_str;

/// The transactions a preview lists, at most.
const PREVIEW_LIMIT: u64 = 100;

/// The suggestion state, which the screens poll while a run is in flight.
// @parity route:GET /ai/rule-suggestions
pub async fn show(Authenticated(user): Authenticated<User>) -> laravel::Result<Json<Value>> {
    Ok(Json(state(&user).await?))
}

/// Starts a run, unless the latest one still holds the next off: the state either way, a `422`
/// for a user with too few transactions.
// @parity route:POST /ai/rule-suggestions/generate
pub async fn generate(Authenticated(user): Authenticated<User>) -> laravel::Result<Response> {
    if !user.has_active_ai_consent().await? {
        return Err(aborted(403));
    }
    if !availability::is_eligible(user.id).await? {
        return Ok((StatusCode::UNPROCESSABLE_ENTITY, Json(state(&user).await?)).into_response());
    }

    if !availability::is_throttled(user.id).await? {
        let run = create!(SuggestionRun {
            user_id: user.id,
            status: SuggestionRunStatus::Pending,
        })
        .await?;
        GenerateRuleSuggestionsJob { run }.dispatch().await?;
    }

    Ok(Json(state(&user).await?).into_response())
}

/// The transactions a group of conditions, OR-ed, would file, recomputed as the user edits them.
// @parity route:POST /ai/rule-suggestions/preview
// @parity form-request:App\Http\Requests\Ai\PreviewRuleSuggestionRequest
pub async fn preview(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Json<Value>> {
    let input = read_trimmed_body(&request)?;
    let mut checks = RawInput::naming_fields_as_written();
    let conditions: Vec<(String, &Value)> = if list(&mut checks, "conditions", input.get("conditions")) {
        entries(input.get("conditions"))
            .into_iter()
            .map(|(key, condition)| (format!("conditions.{key}"), condition))
            .collect()
    } else {
        Vec::new()
    };
    check_conditions(&mut checks, &conditions);
    if !checks.is_valid() {
        return Err(checks.into_errors().into());
    }

    let conditions = parse_conditions(conditions.iter().map(|(_, condition)| *condition));
    let matches = matcher::matching_any(user.id, &conditions, Some(PREVIEW_LIMIT)).await?;

    Ok(Json(json!({
        "match_count": matcher::count_matching_any(user.id, &conditions).await?,
        "total_uncategorized": matcher::total(user.id).await?,
        "transactions": matches
            .iter()
            .map(|transaction| json!({
                "id": transaction.id,
                "description": transaction.description,
                "creditor_name": transaction.creditor_name,
                "debtor_name": transaction.debtor_name,
                "amount": transaction.amount,
                "currency_code": transaction.currency_code,
                "transaction_date": transaction.transaction_date.to_string(),
            }))
            .collect::<Vec<_>>(),
    })))
}

/// Accepts the reviewed groups, as the user may have edited them: one OR rule per group, applied
/// to the uncategorized transactions while onboarding. The rest of the run's suggestions are
/// dismissed.
// @parity route:POST /ai/rule-suggestions/accept
// @parity form-request:App\Http\Requests\Ai\AcceptRuleSuggestionsRequest
pub async fn accept(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Json<Value>> {
    let input = read_trimmed_body(&request)?;
    check_accepted(&input, &user).await?;

    if !user.has_active_ai_consent().await? {
        return Err(aborted(403));
    }
    let run = availability::latest_successful_run(user.id)
        .await?
        .ok_or_else(|| aborted(404))?;

    let groups = entries(input.get("suggestions"));
    let referenced: Vec<Uuid> = groups
        .iter()
        .flat_map(|(_, group)| entries(group.get("ids")))
        .filter_map(|(_, id)| id.as_str().and_then(laravel_uuid))
        .collect();
    // Keyed as the table stores ids, lowercase: PHP's `keyBy('id')` misses an id sent in capitals,
    // which the case-insensitive `whereIn` still matched (and so marks accepted).
    let pending: HashMap<String, RuleSuggestion> = RuleSuggestion::query()
        .filter(
            RuleSuggestion::suggestion_run_id.eq(run.id)
                & RuleSuggestion::id.is_in(referenced)
                & RuleSuggestion::status.eq(RuleSuggestionStatus::Pending),
        )
        .get()
        .await?
        .into_iter()
        .map(|suggestion| (suggestion.id.to_string(), suggestion))
        .collect();

    let accepted = groups
        .iter()
        .filter_map(|(_, group)| accepted_group(group, &pending))
        .collect();
    let apply_to_existing = !user.is_onboarded();
    let summary = apply::apply(&user, accepted, apply_to_existing).await?;

    let pending_ids: Vec<Uuid> = pending.values().map(|suggestion| suggestion.id).collect();
    RuleSuggestion::query()
        .filter(RuleSuggestion::suggestion_run_id.eq(run.id) & RuleSuggestion::id.is_in(pending_ids))
        .update()
        .status(RuleSuggestionStatus::Accepted)
        .await?;
    RuleSuggestion::query()
        .filter(RuleSuggestion::suggestion_run_id.eq(run.id) & RuleSuggestion::status.eq(RuleSuggestionStatus::Pending))
        .update()
        .status(RuleSuggestionStatus::Dismissed)
        .await?;

    Ok(Json(json!({
        "summary": summary,
        "applied_to_existing": apply_to_existing,
    })))
}

/// PHP's `abort()`: a JSON answer says nothing but the status.
fn aborted(status: u16) -> laravel::Error {
    laravel::abort_with(status, "")
}

/// A reviewed group as a rule to create, or `None` when none of its suggestions is still pending.
fn accepted_group(group: &Value, pending: &HashMap<String, RuleSuggestion>) -> Option<AcceptedGroup> {
    let rows: Vec<&RuleSuggestion> = entries(group.get("ids"))
        .into_iter()
        .filter_map(|(_, id)| pending.get(id.as_str().unwrap_or_default()))
        .collect();
    if rows.is_empty() {
        return None;
    }

    let text = |field: &str| group.get(field).and_then(Value::as_str).unwrap_or_default();
    // Validated: an existing category, or else a new one's name.
    let target = match laravel_uuid(text("proposed_category_id")) {
        Some(category_id) => CategoryTarget::Existing(category_id),
        None => CategoryTarget::New {
            name: text("new_category_name").to_owned(),
            direction: if text("new_category_direction") == "inflow" {
                CategoryCashflowDirection::Inflow
            } else {
                CategoryCashflowDirection::Outflow
            },
        },
    };
    let conditions = parse_conditions(entries(group.get("values")).into_iter().map(|(_, value)| value))
        .into_iter()
        .map(|condition| TokenCondition {
            token: php_str::trim(&condition.token).to_lowercase(),
            ..condition
        })
        .collect();

    Some(AcceptedGroup {
        conditions,
        target,
        confidence: max_confidence(rows.iter().copied()),
    })
}

fn max_confidence<'a>(rows: impl Iterator<Item = &'a RuleSuggestion>) -> f64 {
    rows.map(RuleSuggestion::confidence_f64)
        .fold(f64::NEG_INFINITY, f64::max)
}

/// The body as the `web` group's `TrimStrings` and `ConvertEmptyStringsToNull` leave it.
fn read_trimmed_body(request: &Request) -> laravel::Result<Map<String, Value>> {
    Ok(trimmed_object(request.parse()?))
}

/// `AcceptRuleSuggestionsRequest`: its rules, in their order, then `withValidator`'s check that each
/// group has a category to file into.
async fn check_accepted(input: &Map<String, Value>, user: &User) -> laravel::Result<()> {
    let mut checks = RawInput::naming_fields_as_written();
    let groups = if list(&mut checks, "suggestions", input.get("suggestions")) {
        entries(input.get("suggestions"))
    } else {
        Vec::new()
    };
    let field = |key: &str, name: &str| format!("suggestions.{key}.{name}");

    for (key, group) in &groups {
        list(&mut checks, &field(key, "ids"), group.get("ids"));
    }
    for (key, group) in &groups {
        for (index, id) in entries(group.get("ids")) {
            if !id.as_str().is_some_and(|id| laravel_uuid(id).is_some()) {
                let name = field(key, &format!("ids.{index}"));
                checks.reject(&name, &format!("The {name} field must be a valid UUID."));
            }
        }
    }
    for (key, group) in &groups {
        list(&mut checks, &field(key, "values"), group.get("values"));
    }
    let conditions: Vec<(String, &Value)> = groups
        .iter()
        .flat_map(|(key, group)| {
            entries(group.get("values"))
                .into_iter()
                .map(move |(index, value)| (field(key, &format!("values.{index}")), value))
        })
        .collect();
    check_conditions(&mut checks, &conditions);

    for (key, group) in &groups {
        let name = field(key, "proposed_category_id");
        // `exists` is skipped once an earlier rule failed: only a string reaches it.
        let id = non_null(group.get("proposed_category_id")).and_then(|value| checks.text(&name, value, usize::MAX));
        if let Some(id) = id
            && !user_owns_category(user, id).await?
        {
            checks.reject(&name, &format!("The selected {name} is invalid."));
        }
    }
    for (key, group) in &groups {
        if let Some(value) = non_null(group.get("new_category_name")) {
            checks.text(&field(key, "new_category_name"), value, 255);
        }
    }
    for (key, group) in &groups {
        let name = field(key, "new_category_direction");
        if let Some(value) = non_null(group.get("new_category_direction")) {
            checks.text(&name, value, usize::MAX);
            checks.one_of(&name, value, &["inflow", "outflow"]);
        }
    }

    // `(array) $this->input('suggestions', [])`: a scalar is a list of one.
    let cast = match non_null(input.get("suggestions")) {
        None => Vec::new(),
        Some(Value::Array(_) | Value::Object(_)) => entries(input.get("suggestions")),
        Some(scalar) => vec![("0".to_owned(), scalar)],
    };
    for (key, group) in cast {
        if !filled(group.get("proposed_category_id")) && !filled(group.get("new_category_name")) {
            checks.reject(
                &field(&key, "proposed_category_id"),
                "Each suggestion needs an existing category or a new category name.",
            );
        }
    }

    if checks.is_valid() {
        Ok(())
    } else {
        Err(checks.into_errors().into())
    }
}

/// `required|array|min:1`: whether it holds a list to go through.
fn list(checks: &mut RawInput, field: &str, value: Option<&Value>) -> bool {
    match checks.required(field, value) {
        None => false,
        Some(Value::Array(_) | Value::Object(_)) => true,
        Some(_) => {
            checks.reject(field, &format!("The {field} field must be an array."));
            false
        }
    }
}

/// The `.*.match_field`, `.*.match_operator` and `.*.match_token` rules, each over every condition
/// before the next, as Laravel goes through them. Each condition comes with the name of its field.
fn check_conditions(checks: &mut RawInput, conditions: &[(String, &Value)]) {
    for (rule, choices) in [
        ("match_field", &Field::NAMES[..]),
        ("match_operator", &Operator::NAMES[..]),
    ] {
        for (prefix, condition) in conditions {
            let field = format!("{prefix}.{rule}");
            if let Some(value) = checks.required(&field, condition.get(rule)) {
                checks.text(&field, value, usize::MAX);
                checks.one_of(&field, value, choices);
            }
        }
    }
    for (prefix, condition) in conditions {
        let field = format!("{prefix}.match_token");
        if let Some(value) = checks.required(&field, condition.get("match_token")) {
            checks.text(&field, value, 255);
        }
    }
}

/// `userOwned('categories')`, Laravel's `exists` rule among the user's categories, deleted ones
/// included.
async fn user_owns_category(user: &User, id: &str) -> laravel::Result<bool> {
    let Some(id) = laravel_uuid(id) else {
        return Ok(false);
    };

    db::table("categories")
        .filter(col("user_id").eq(user.id) & col("id").eq(id))
        .exists()
        .await
}

fn non_null(value: Option<&Value>) -> Option<&Value> {
    value.filter(|value| !value.is_null())
}

/// A PHP array's entries: a list's or an object's, none for anything else.
fn entries(value: Option<&Value>) -> Vec<(String, &Value)> {
    match value {
        Some(Value::Array(values)) => values
            .iter()
            .enumerate()
            .map(|(index, value)| (index.to_string(), value))
            .collect(),
        Some(Value::Object(values)) => values.iter().map(|(key, value)| (key.clone(), value)).collect(),
        _ => Vec::new(),
    }
}

/// Match values, as the client sends them, as the matcher's conditions; one on a field it doesn't
/// read is left out, as the matcher leaves it.
fn parse_conditions<'a>(values: impl Iterator<Item = &'a Value>) -> Vec<TokenCondition> {
    values
        .filter_map(|value| {
            let text = |key: &str| value.get(key).and_then(Value::as_str).unwrap_or_default();
            parse_condition(text("match_field"), text("match_operator"), text("match_token"))
        })
        .collect()
}

fn parse_condition(field: &str, operator: &str, token: &str) -> Option<TokenCondition> {
    Some(TokenCondition {
        field: Field::parse(field)?,
        operator: Operator::parse(operator),
        token: token.to_owned(),
    })
}

/// `state()`: consent, eligibility, throttle and the latest run, with its pending suggestions once
/// it completed.
async fn state(user: &User) -> laravel::Result<Value> {
    let run = availability::latest_run(user.id).await?;
    let throttled_until = availability::throttled_until(user.id).await?;
    let suggestions = match &run {
        Some(run) if run.status == SuggestionRunStatus::Completed => suggestion_cards(user, run).await?,
        _ => Vec::new(),
    };

    Ok(json!({
        "available": true,
        "consented": user.has_active_ai_consent().await?,
        // Whether the consent screen is asking again, and owes the reason.
        "previously_consented": user.ai_consents().exists().await?,
        "requires_upgrade": requires_upgrade(user).await?,
        "eligible": availability::is_eligible(user.id).await?,
        "transaction_count": availability::transaction_count(user.id).await?,
        "estimate_count": availability::estimate_count(user.id).await?,
        "min_transactions": AiSuggestions::eligibility_min_transactions().await?,
        "auto_select_confidence": AiSuggestions::auto_select_confidence().await?,
        "throttled": throttled_until.is_some(),
        "throttled_until": throttled_until.map(php_date::iso8601),
        "run": run.map(|run| json!({
            "id": run.id,
            "status": run.status,
            "merchants_considered": run.merchants_considered,
            "suggestions_count": run.suggestions_count,
        })),
        "suggestions": suggestions,
    }))
}

/// Whether turning suggestions on would put the user on a paid plan: not with the plan, nor with a
/// bank already linked, which needs it anyway.
async fn requires_upgrade(user: &User) -> laravel::Result<bool> {
    if user.has_pro_plan().await? {
        return Ok(false);
    }

    Ok(!user.banking_connections().exists().await?)
}

/// `serializeSuggestions()`: the run's pending suggestions as one card per target category, their
/// values OR-ed, the cards whose rule would file too few transactions left out, the broadest first.
async fn suggestion_cards(user: &User, run: &SuggestionRun) -> laravel::Result<Vec<Value>> {
    let minimum = AiSuggestions::min_match_count().await?;
    let suggestions = RuleSuggestion::query()
        .filter(RuleSuggestion::suggestion_run_id.eq(run.id) & RuleSuggestion::status.eq(RuleSuggestionStatus::Pending))
        .with(RuleSuggestion::proposed_category)
        .order_by(RuleSuggestion::confidence.desc())
        .order_by(RuleSuggestion::group_size.desc())
        .get()
        .await?;

    let mut groups: IndexMap<String, Vec<RuleSuggestion>> = IndexMap::new();
    for suggestion in suggestions {
        groups
            .entry(suggestion.category_group_key())
            .or_default()
            .push(suggestion);
    }

    let mut cards = Vec::new();
    for (key, items) in groups {
        let conditions: Vec<TokenCondition> = items
            .iter()
            .filter_map(|item| parse_condition(&item.match_field, &item.match_operator, &item.match_token))
            .collect();
        let group_size = matcher::count_matching_any(user.id, &conditions).await?;
        if i64::try_from(group_size)? >= minimum {
            cards.push((group_size, suggestion_card(key, &items, group_size)));
        }
    }
    cards.sort_by(|(a, _), (b, _)| b.cmp(a));

    Ok(cards.into_iter().map(|(_, card)| card).collect())
}

fn suggestion_card(key: String, items: &[RuleSuggestion], group_size: u64) -> Value {
    let first = &items[0];
    let proposed_category = first.proposed_category.try_loaded().and_then(Option::as_ref);

    json!({
        "id": key,
        "confidence": max_confidence(items.iter()),
        "group_size": group_size,
        "sample_descriptions": samples(items),
        "proposed_category": proposed_category.map(|category| json!({
            "id": category.id,
            "name": category.name,
        })),
        "new_category_name": first.new_category_name,
        "new_category_direction": first.new_category_direction,
        "values": items
            .iter()
            .map(|item| json!({
                "id": item.id,
                "match_field": item.match_field,
                "match_operator": item.match_operator,
                "match_token": item.match_token,
                "group_size": item.group_size,
            }))
            .collect::<Vec<_>>(),
    })
}

/// The first three samples of the card's suggestions, told apart as PHP's `unique()` does, loosely.
fn samples(items: &[RuleSuggestion]) -> Vec<Value> {
    let mut samples: Vec<Value> = Vec::new();
    for item in items {
        for (_, sample) in entries(item.sample_descriptions.as_ref()) {
            if !samples.iter().any(|kept| php_loosely_equal(kept, sample)) {
                samples.push(sample.clone());
            }
        }
    }
    samples.truncate(3);

    samples
}
