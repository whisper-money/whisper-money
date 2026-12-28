//! `Api\V1\BudgetController` with `BudgetResource`, `BudgetPeriodResource` and its form requests:
//! the caller's own budgets, across the whole account rather than a space, written through
//! [`budgets`].

use std::collections::HashMap;

use indexmap::IndexMap;
use laravel::db::{self, FromRow};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::validation::invalid;
use serde_json::{Value, json};

use super::cursor::{self, NEWEST_FIRST};
use super::input::{ApiInput, Rule, Validator, cast_to_string, int_value, is_empty};
use super::{Owned, enum_from, found_among, sent_ids};
use crate::enums::{BudgetExpenseType, BudgetPeriodType, RolloverType};
use crate::http::handlers::boolean_input;
use crate::models::concerns::{Archivable, SoftDeletes};
use crate::models::{Budget, BudgetPeriod, BudgetTransaction, SavingsGoal, User, model_date};
use crate::rules::laravel_uuid;
use crate::services::budgets::{self, BudgetChanges, NewBudget};

/// `Budget::MAX_ALLOCATED_AMOUNT`, the same as a savings goal's.
const MAX_ALLOCATED_AMOUNT: i64 = SavingsGoal::MAX_AMOUNT;

pub(crate) const PERIOD_TYPES: [&str; 5] = ["monthly", "weekly", "biweekly", "yearly", "quarterly"];
pub(crate) const ROLLOVER_TYPES: [&str; 2] = ["carry_over", "reset"];
const EXPENSE_TYPES: [&str; 2] = ["fixed", "variable"];

/// What a budget is built on (`UpdateBudgetRequest::FixedFields`): its periods are calculated over
/// its history, so these stay as created.
const FIXED_FIELDS: [&str; 6] = [
    "period_type",
    "period_start_day",
    "rollover_type",
    "is_catch_all",
    "category_ids",
    "label_ids",
];

/// The caller's running budgets, newest first, each with the period in progress.
// @parity route:GET /api/v1/budgets
pub async fn index(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Json<Value>> {
    let query = Budget::query().filter(Budget::user_id.eq(user.id) & Budget::active());
    let (rows, has_more) = cursor::page(&request, "budgets", query, NEWEST_FIRST).await?;

    Ok(cursor::answer(shown(&user, &rows).await?, has_more))
}

/// One of the caller's budgets, archived ones included.
// @parity route:GET /api/v1/budgets/{budget}
pub async fn show(
    Authenticated(user): Authenticated<User>,
    Params(id): Params<String>,
) -> laravel::Result<Json<Value>> {
    let budget = owned(&user, &id).await?;

    answer(&user, &budget).await
}

/// Creates a budget with the period in progress and the one before it, backfilled in the
/// background.
// @parity route:POST /api/v1/budgets
// @parity form-request:App\Http\Requests\Api\V1\StoreBudgetRequest
pub async fn store(Authenticated(user): Authenticated<User>, mut request: Request) -> laravel::Result<Response> {
    let input = ApiInput::read(&mut request).await?;
    let categories = Owned::Categories
        .found_of_user(&user, input.get("category_ids"))
        .await?;
    let labels = Owned::Labels.found_of_user(&user, input.get("label_ids")).await?;
    let is_catch_all = input.get("is_catch_all").is_some_and(boolean_input);
    let refusals = tracking_refusals(&user, is_catch_all, &input).await?;
    validate_new(&input, &categories, &labels, refusals)?;

    let budget = budgets::create(
        &user,
        NewBudget {
            expense_type: input.text("expense_type").and_then(enum_from).unwrap_or_default(),
            ..new_budget(&input, is_catch_all)?
        },
        input.get("allocated_amount").map_or(0, int_value),
        &sent_ids(input.get("category_ids")),
        &sent_ids(input.get("label_ids")),
    )
    .await?;

    Ok((StatusCode::CREATED, answer(&user, &fresh(budget.id).await?).await?).into_response())
}

/// The budget a valid create input describes, of the default expense type.
///
/// # Errors
///
/// Fails when the period or the rollover isn't a valid one.
pub(crate) fn new_budget(input: &ApiInput, is_catch_all: bool) -> laravel::Result<NewBudget> {
    Ok(NewBudget {
        name: input.text("name").unwrap_or_default().to_owned(),
        period_type: period_type(input).or_abort(422)?,
        period_start_day: input
            .get("period_start_day")
            .filter(|day| !is_empty(day))
            .and_then(|day| i32::try_from(int_value(day)).ok()),
        rollover_type: input
            .text("rollover_type")
            .and_then(enum_from::<RolloverType>)
            .or_abort(422)?,
        expense_type: BudgetExpenseType::default(),
        is_catch_all,
    })
}

fn period_type(input: &ApiInput) -> Option<BudgetPeriodType> {
    input
        .get("period_type")
        .and_then(|value| enum_from(&cast_to_string(value)))
}

/// `BudgetService::createRules`, but `is_catch_all`'s, which each caller has in its own place.
pub(crate) fn create_rules(validator: &mut Validator<'_>, input: &ApiInput) {
    // The day's range depends on the period type, and is left unchecked for one that isn't.
    let mut start_day = vec![Rule::Sometimes, Rule::Nullable, Rule::Integer];
    if let Some(period_type) = period_type(input) {
        let range = period_type.start_day_range();
        start_day.extend([Rule::Min(i64::from(*range.start())), Rule::Max(i64::from(*range.end()))]);
    }

    validator
        .field("name", &[Rule::Required, Rule::String, Rule::Max(255)])
        .field("allocated_amount", &allocated_amount_rules(Rule::Required))
        .field("period_type", &[Rule::Required, Rule::OneOf(&PERIOD_TYPES)])
        .field("rollover_type", &[Rule::Required, Rule::OneOf(&ROLLOVER_TYPES)])
        .field("period_start_day", &start_day);
}

/// `BudgetService::updateRules`.
pub(crate) fn update_rules(validator: &mut Validator<'_>) {
    validator
        .field("name", &[Rule::Sometimes, Rule::String, Rule::Max(255)])
        .field("allocated_amount", &allocated_amount_rules(Rule::Sometimes));
}

/// `StoreBudgetRequest`'s rules, with the ids found among the caller's categories and labels and
/// the `after` hook's refusals.
fn validate_new(
    input: &ApiInput,
    categories: &[String],
    labels: &[String],
    refusals: IndexMap<String, String>,
) -> laravel::Result<()> {
    // The request's own messages for `exists` (`messages()`).
    let category_is_owned = found_among(categories, || {
        "The :attribute is not one of your categories. A budget can only track your own categories.".to_owned()
    });
    let label_is_owned = found_among(labels, || {
        "The :attribute is not one of your labels. A budget can only track your own labels.".to_owned()
    });

    let mut validator = Validator::new(input);
    create_rules(&mut validator, input);
    validator
        .field("expense_type", &[Rule::Sometimes, Rule::OneOf(&EXPENSE_TYPES)])
        .field("is_catch_all", &[Rule::Sometimes, Rule::Boolean])
        .field("category_ids", &[Rule::Sometimes, Rule::Array, Rule::Max(100)])
        .field("label_ids", &[Rule::Sometimes, Rule::Array, Rule::Max(100)])
        // Laravel validates the items a wildcard reaches after every plain field.
        .items(
            "category_ids",
            &[
                Rule::String,
                Rule::Distinct { ignore_case: false },
                Rule::Exists(&category_is_owned),
            ],
        )
        .items(
            "label_ids",
            &[
                Rule::String,
                Rule::Distinct { ignore_case: false },
                Rule::Exists(&label_is_owned),
            ],
        );
    let unknown = validator.unknown_field_refusals();
    validator.add_refusals(refusals.into_iter().chain(unknown).collect());

    validator.finish()
}

/// Changes the name, the limit or the expense type. A new limit applies to the period in progress
/// and every later one. What the budget is built on can't change, nor can an archived budget.
// @parity route:PATCH /api/v1/budgets/{budget}
// @parity form-request:App\Http\Requests\Api\V1\UpdateBudgetRequest
pub async fn update(
    Authenticated(user): Authenticated<User>,
    Params(id): Params<String>,
    mut request: Request,
) -> laravel::Result<Json<Value>> {
    let mut budget = owned(&user, &id).await?;
    if budget.is_archived() {
        invalid!(budget => format!(
            "Budget {} is archived and can no longer be changed. Archiving cannot be undone, but you can still delete it.",
            budget.id
        ));
    }

    let input = ApiInput::read(&mut request).await?;
    let mut validator = Validator::new(&input);
    update_rules(&mut validator);
    validator.field("expense_type", &[Rule::Sometimes, Rule::OneOf(&EXPENSE_TYPES)]);
    let mut refusals = validator.unknown_field_refusals();
    for field in FIXED_FIELDS.into_iter().filter(|field| input.has(field)) {
        refusals.insert(
            field.to_owned(),
            format!(
                "A budget's {field} is fixed once it is created, because its periods are calculated over its history. To change it, delete the budget and create it again."
            ),
        );
    }
    validator.add_refusals(refusals);
    validator.finish()?;

    budgets::update(
        &mut budget,
        BudgetChanges {
            name: input.text("name").map(str::to_owned),
            expense_type: input.text("expense_type").and_then(enum_from),
            ..BudgetChanges::default()
        },
        input.get("allocated_amount").map(int_value),
    )
    .await?;

    answer(&user, &fresh(budget.id).await?).await
}

/// Deletes the budget with its periods, archived ones included; the transactions it tracked stay.
// @parity route:DELETE /api/v1/budgets/{budget}
// @parity form-request:App\Http\Requests\Api\V1\DeleteBudgetRequest
pub async fn destroy(
    Authenticated(user): Authenticated<User>,
    Params(id): Params<String>,
    mut request: Request,
) -> laravel::Result<Json<Value>> {
    let mut budget = owned(&user, &id).await?;
    let input = ApiInput::read(&mut request).await?;
    Validator::new(&input).refuse_unknown_fields().finish()?;

    budgets::delete(&mut budget).await?;

    Ok(Json(json!({ "id": budget.id, "deleted": true })))
}

/// `Budget::ownedByOrFail`: the caller's own budget with this id, archived or not. Any other is a
/// `404`.
async fn owned(user: &User, id: &str) -> laravel::Result<Budget> {
    let Some(id) = laravel_uuid(id) else {
        laravel::abort!(404);
    };

    Budget::query()
        .filter(Budget::user_id.eq(user.id) & Budget::not_deleted() & Budget::id.eq(id))
        .first()
        .await?
        .or_abort(404)
}

/// The budget as it now is (`refresh()`).
async fn fresh(id: Uuid) -> laravel::Result<Budget> {
    Budget::find_or_fail(id).await
}

async fn answer(user: &User, budget: &Budget) -> laravel::Result<Json<Value>> {
    let shown = shown(user, std::slice::from_ref(budget)).await?;

    Ok(Json(json!({ "data": shown.into_iter().next() })))
}

/// `allocated_amount`'s rules, after `required` or `sometimes`.
fn allocated_amount_rules(presence: Rule<'static>) -> [Rule<'static>; 4] {
    [presence, Rule::Integer, Rule::Min(0), Rule::Max(MAX_ALLOCATED_AMOUNT)]
}

/// `BudgetService::trackingRefusals`: a new budget needs something to watch, and only one running
/// catch-all is allowed. The field refused and why, or `None`.
///
/// # Errors
///
/// Fails when the budgets can't be read.
pub(crate) async fn tracking_refusal(
    user: &User,
    is_catch_all: bool,
    names_some: bool,
) -> laravel::Result<Option<(&'static str, &'static str)>> {
    if !is_catch_all && !names_some {
        return Ok(Some((
            "category_ids",
            "Pass at least one category or label to track, or set is_catch_all to true.",
        )));
    }
    if is_catch_all
        && Budget::query()
            .filter(Budget::user_id.eq(user.id) & Budget::active() & Budget::is_catch_all.eq(true))
            .exists()
            .await?
    {
        return Ok(Some(("is_catch_all", "This account already has a catch-all budget.")));
    }

    Ok(None)
}

/// [`tracking_refusal`] and the catch-all's own, which takes nothing named, on the input as sent.
async fn tracking_refusals(
    user: &User,
    is_catch_all: bool,
    input: &ApiInput,
) -> laravel::Result<IndexMap<String, String>> {
    let names_some = ["category_ids", "label_ids"]
        .into_iter()
        .any(|field| php_array_has_items(input.get(field)));
    let mut refusals = IndexMap::new();
    if let Some((field, message)) = tracking_refusal(user, is_catch_all, names_some).await? {
        refusals.insert(field.to_owned(), message.to_owned());
    }
    if is_catch_all && names_some {
        refusals.insert(
            "is_catch_all".to_owned(),
            "A catch-all budget tracks every expense category no other budget tracks: leave category_ids and label_ids out."
                .to_owned(),
        );
    }

    Ok(refusals)
}

/// Whether PHP's `(array)` of the field holds anything: a missing field or `null` is empty, a
/// list or an object by its items, and any other value is one item.
fn php_array_has_items(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Array(items)) => !items.is_empty(),
        Some(Value::Object(items)) => !items.is_empty(),
        Some(_) => true,
    }
}

/// What a budget tracks: the categories or labels its pivot table links.
#[derive(Clone, Copy)]
pub(crate) enum Tracked {
    Categories,
    Labels,
}

/// These budgets as `BudgetResource` shows them, in their order.
async fn shown(user: &User, budgets: &[Budget]) -> laravel::Result<Vec<Value>> {
    let ids: Vec<Uuid> = budgets.iter().map(|budget| budget.id).collect();
    let categories = tracked(&ids, Tracked::Categories).await?;
    let labels = tracked(&ids, Tracked::Labels).await?;
    let periods = current_periods(user, &ids).await?;

    Ok(budgets
        .iter()
        .map(|budget| resource(budget, user, &categories, &labels, periods.get(&budget.id)))
        .collect())
}

// @parity api-resource:App\Http\Resources\V1\BudgetResource
fn resource(
    budget: &Budget,
    user: &User,
    categories: &[TrackedRow],
    labels: &[TrackedRow],
    period: Option<&Value>,
) -> Value {
    json!({
        "id": budget.id,
        "name": budget.name,
        "period_type": super::enum_value(budget.period_type),
        "period_start_day": budget.period_start_day,
        "rollover_type": super::enum_value(budget.rollover_type),
        "expense_type": super::enum_value(budget.expense_type),
        "is_catch_all": budget.is_catch_all,
        "categories": tracked_by(budget, categories),
        "labels": tracked_by(budget, labels),
        "currency": user.currency_code,
        "current_period": period,
        "archived_at": budget.archived_at.map(model_date::iso8601),
        "created_at": budget.created_at.map(model_date::iso8601),
        "updated_at": budget.updated_at.map(model_date::iso8601),
    })
}

/// The budget's own among the categories or labels read, as every row shows them.
pub(crate) fn tracked_by(budget: &Budget, rows: &[TrackedRow]) -> Vec<Value> {
    rows.iter()
        .filter(|row| row.pivot_budget_id == budget.id)
        .map(|row| json!({ "id": row.id, "name": row.name }))
        .collect()
}

/// A category or label a budget tracks, as the eager load of `categories:id,name` reads it. The
/// query also selects the pivot's other key, unread, so it is PHP's to the column.
#[derive(FromRow)]
pub(crate) struct TrackedRow {
    id: Uuid,
    name: String,
    pivot_budget_id: Uuid,
}

/// The live categories or labels these budgets track, read with the very query PHP's eager load
/// of `categories:id,name` (or `labels:id,name`) runs. PHP shows them in the order the database
/// hands them back, which follows the plan MySQL picks for that query: the same columns keep the
/// same plan, so don't trim them or add an order.
pub(crate) async fn tracked(budget_ids: &[Uuid], kind: Tracked) -> laravel::Result<Vec<TrackedRow>> {
    if budget_ids.is_empty() {
        return Ok(Vec::new());
    }
    let ids = budget_ids.to_vec();

    match kind {
        Tracked::Categories => {
            db::table("categories")
                .join(
                    "budget_category",
                    db::col("categories.id").eq(db::col("budget_category.category_id")),
                )
                .filter(db::col("budget_category.budget_id").is_in(ids) & db::col("categories.deleted_at").is_null())
                .select((
                    db::raw!("categories.id").alias("id"),
                    db::raw!("categories.name").alias("name"),
                    db::raw!("budget_category.budget_id").alias("pivot_budget_id"),
                    db::raw!("budget_category.category_id").alias("pivot_category_id"),
                ))
                .get::<TrackedRow>()
                .await
        }
        Tracked::Labels => {
            db::table("labels")
                .join(
                    "budget_label",
                    db::col("labels.id").eq(db::col("budget_label.label_id")),
                )
                .filter(db::col("budget_label.budget_id").is_in(ids) & db::col("labels.deleted_at").is_null())
                .select((
                    db::raw!("labels.id").alias("id"),
                    db::raw!("labels.name").alias("name"),
                    db::raw!("budget_label.budget_id").alias("pivot_budget_id"),
                    db::raw!("budget_label.label_id").alias("pivot_label_id"),
                ))
                .get::<TrackedRow>()
                .await
        }
    }
}

/// Each budget's period in progress (`currentPeriods`: the periods covering the owner's today,
/// latest start first), as `BudgetPeriodResource` shows it.
pub(crate) async fn current_periods(user: &User, budget_ids: &[Uuid]) -> laravel::Result<HashMap<Uuid, Value>> {
    if budget_ids.is_empty() {
        return Ok(HashMap::new());
    }

    let periods = BudgetPeriod::query()
        .filter(BudgetPeriod::budget_id.is_in(budget_ids.to_vec()) & BudgetPeriod::covering(user.local_today()))
        .order_by(BudgetPeriod::start_date.desc())
        .get()
        .await?;
    let mut spent: HashMap<Uuid, i64> = HashMap::new();
    for row in BudgetTransaction::query()
        .filter(BudgetTransaction::budget_period_id.is_in(periods.iter().map(|period| period.id).collect::<Vec<_>>()))
        .get()
        .await?
    {
        *spent.entry(row.budget_period_id).or_default() += row.amount;
    }

    let mut current = HashMap::new();
    for period in &periods {
        current
            .entry(period.budget_id)
            .or_insert_with(|| period_resource(period, spent.get(&period.id).copied().unwrap_or(0)));
    }

    Ok(current)
}

// @parity api-resource:App\Http\Resources\V1\BudgetPeriodResource
fn period_resource(period: &BudgetPeriod, spent: i64) -> Value {
    json!({
        "id": period.id,
        "start_date": period.start_date.to_string(),
        "end_date": period.end_date.to_string(),
        "allocated_amount": period.allocated_amount,
        "carried_over_amount": period.carried_over_amount,
        "spent_amount": spent,
        "remaining_amount": period.allocated_amount - spent,
        "processing_historical": period.processing_historical,
    })
}
