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
use super::enum_from;
use super::input::{ApiInput, Rule, Validator, int_value, php_string};
use crate::enums::{BudgetPeriodType, RolloverType};
use crate::http::handlers::php_boolean;
use crate::models::concerns::{Archivable, SoftDeletes};
use crate::models::{Budget, BudgetPeriod, BudgetTransaction, Category, Label, User, php_date};
use crate::rules::laravel_uuid;
use crate::services::budgets::{self, BudgetChanges, NewBudget};

/// `Budget::MAX_ALLOCATED_AMOUNT`, `SavingsGoal::MAX_AMOUNT`.
const MAX_ALLOCATED_AMOUNT: i64 = 100_000_000_000;

const PERIOD_TYPES: [&str; 5] = ["monthly", "weekly", "biweekly", "yearly", "quarterly"];
const ROLLOVER_TYPES: [&str; 2] = ["carry_over", "reset"];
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
    let categories = owned_ids(&user, Tracked::Categories, input.get("category_ids")).await?;
    let labels = owned_ids(&user, Tracked::Labels, input.get("label_ids")).await?;
    let is_catch_all = input.get("is_catch_all").is_some_and(php_boolean);
    let refusals = tracking_refusals(&user, is_catch_all, &input).await?;
    let period_type = input
        .get("period_type")
        .and_then(|value| enum_from::<BudgetPeriodType>(&php_string(value)));
    validate_new(&input, period_type, &categories, &labels, refusals)?;

    let budget = budgets::create(
        &user,
        NewBudget {
            name: input.text("name").unwrap_or_default().to_owned(),
            period_type: period_type.or_abort(422)?,
            period_start_day: input
                .get("period_start_day")
                .filter(|day| !day.is_null())
                .and_then(|day| i32::try_from(int_value(day)).ok()),
            rollover_type: input
                .text("rollover_type")
                .and_then(enum_from::<RolloverType>)
                .or_abort(422)?,
            expense_type: input.text("expense_type").and_then(enum_from).unwrap_or_default(),
            is_catch_all,
        },
        input.get("allocated_amount").map_or(0, int_value),
        &tracked_ids(input.get("category_ids")),
        &tracked_ids(input.get("label_ids")),
    )
    .await?;

    Ok((StatusCode::CREATED, answer(&user, &fresh(budget.id).await?).await?).into_response())
}

/// `StoreBudgetRequest`'s rules, with the ids found among the caller's categories and labels and
/// the `after` hook's refusals.
fn validate_new(
    input: &ApiInput,
    period_type: Option<BudgetPeriodType>,
    categories: &[String],
    labels: &[String],
    refusals: IndexMap<String, String>,
) -> laravel::Result<()> {
    let category_is_owned = Tracked::Categories.check(categories);
    let label_is_owned = Tracked::Labels.check(labels);
    // The day's range depends on the period type, and is left unchecked for one that isn't.
    let mut start_day = vec![Rule::Sometimes, Rule::Nullable, Rule::Integer];
    if let Some(period_type) = period_type {
        let range = period_type.start_day_range();
        start_day.extend([Rule::Min(i64::from(*range.start())), Rule::Max(i64::from(*range.end()))]);
    }

    let mut validator = Validator::new(input);
    validator
        .field("name", &[Rule::Required, Rule::String, Rule::Max(255)])
        .field("allocated_amount", &allocated_amount_rules(Rule::Required))
        .field("period_type", &[Rule::Required, Rule::OneOf(&PERIOD_TYPES)])
        .field("rollover_type", &[Rule::Required, Rule::OneOf(&ROLLOVER_TYPES)])
        .field("period_start_day", &start_day)
        .field("expense_type", &[Rule::Sometimes, Rule::OneOf(&EXPENSE_TYPES)])
        .field("is_catch_all", &[Rule::Sometimes, Rule::Boolean])
        .field("category_ids", &[Rule::Sometimes, Rule::Array, Rule::Max(100)])
        .items(
            "category_ids",
            &[
                Rule::String,
                Rule::Distinct { ignore_case: false },
                Rule::Exists(&category_is_owned),
            ],
        )
        .field("label_ids", &[Rule::Sometimes, Rule::Array, Rule::Max(100)])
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
    validator
        .field("name", &[Rule::Sometimes, Rule::String, Rule::Max(255)])
        .field("allocated_amount", &allocated_amount_rules(Rule::Sometimes))
        .field("expense_type", &[Rule::Sometimes, Rule::OneOf(&EXPENSE_TYPES)]);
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

/// `BudgetService::trackingRefusals` and the catch-all's own refusal, on the input as sent:
/// something to watch, one running catch-all at most, and nothing named for a catch-all.
async fn tracking_refusals(
    user: &User,
    is_catch_all: bool,
    input: &ApiInput,
) -> laravel::Result<IndexMap<String, String>> {
    let names_some = |field: &str| php_array_has_items(input.get(field));
    let mut refusals = IndexMap::new();
    if !is_catch_all && !names_some("category_ids") && !names_some("label_ids") {
        refusals.insert(
            "category_ids".to_owned(),
            "Pass at least one category or label to track, or set is_catch_all to true.".to_owned(),
        );
    } else if is_catch_all
        && Budget::query()
            .filter(Budget::user_id.eq(user.id) & Budget::active() & Budget::is_catch_all.eq(true))
            .exists()
            .await?
    {
        refusals.insert(
            "is_catch_all".to_owned(),
            "This account already has a catch-all budget.".to_owned(),
        );
    }
    if is_catch_all && (names_some("category_ids") || names_some("label_ids")) {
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

/// A validated list of ids: each one names a row of the caller's.
fn tracked_ids(value: Option<&Value>) -> Vec<Uuid> {
    let items: Vec<&Value> = match value {
        Some(Value::Array(items)) => items.iter().collect(),
        Some(Value::Object(items)) => items.values().collect(),
        _ => Vec::new(),
    };

    items
        .into_iter()
        .filter_map(|id| id.as_str().and_then(laravel_uuid))
        .collect()
}

/// What a budget tracks, and so the table `StoreBudgetRequest::userOwned` looks its ids up in.
#[derive(Clone, Copy)]
enum Tracked {
    Categories,
    Labels,
}

impl Tracked {
    /// The `exists` rule with its lookup made: the id is one of `owned`. Its message is the
    /// request's own (`messages()`).
    fn check(self, owned: &[String]) -> impl Fn(&Value) -> Option<String> + '_ {
        move |value| {
            let fits = value.as_str().is_some_and(|id| owned.contains(&id.to_lowercase()));
            (!fits).then(|| match self {
                Self::Categories => {
                    "The :attribute is not one of your categories. A budget can only track your own categories."
                        .to_owned()
                }
                Self::Labels => {
                    "The :attribute is not one of your labels. A budget can only track your own labels.".to_owned()
                }
            })
        }
    }
}

/// Which of the ids sent in `value` name a row of the caller's in the table, deleted ones and those
/// of any space included (`Rule::exists($table)->where('user_id', …)`), lowercased. One query
/// for them all.
async fn owned_ids(user: &User, tracked: Tracked, value: Option<&Value>) -> laravel::Result<Vec<String>> {
    let sent = super::sent_ids(value);
    if sent.is_empty() {
        return Ok(Vec::new());
    }

    let found = match tracked {
        Tracked::Categories => {
            Category::query()
                .filter(Category::user_id.eq(user.id) & Category::id.is_in(sent))
                .pluck(Category::id)
                .await?
        }
        Tracked::Labels => {
            Label::query()
                .filter(Label::user_id.eq(user.id) & Label::id.is_in(sent))
                .pluck(Label::id)
                .await?
        }
    };

    Ok(found.iter().map(|id| id.to_string().to_lowercase()).collect())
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
    let of_budget = |rows: &[TrackedRow]| -> Vec<Value> {
        rows.iter()
            .filter(|row| row.pivot_budget_id == budget.id)
            .map(|row| json!({ "id": row.id, "name": row.name }))
            .collect()
    };

    json!({
        "id": budget.id,
        "name": budget.name,
        "period_type": super::enum_value(budget.period_type),
        "period_start_day": budget.period_start_day,
        "rollover_type": super::enum_value(budget.rollover_type),
        "expense_type": super::enum_value(budget.expense_type),
        "is_catch_all": budget.is_catch_all,
        "categories": of_budget(categories),
        "labels": of_budget(labels),
        "currency": user.currency_code,
        "current_period": period,
        "archived_at": budget.archived_at.map(php_date::iso8601),
        "created_at": budget.created_at.map(php_date::iso8601),
        "updated_at": budget.updated_at.map(php_date::iso8601),
    })
}

/// A category or label a budget tracks, as the eager load of `categories:id,name` reads it.
#[derive(FromRow)]
struct TrackedRow {
    id: Uuid,
    name: String,
    pivot_budget_id: Uuid,
}

/// The live categories or labels these budgets track, read with the very query PHP's eager load
/// of `categories:id,name` (or `labels:id,name`) runs. PHP shows them in the order the database
/// hands them back, which follows the plan MySQL picks for that query: the same columns keep the
/// same plan, so don't trim them or add an order.
async fn tracked(budget_ids: &[Uuid], kind: Tracked) -> laravel::Result<Vec<TrackedRow>> {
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
async fn current_periods(user: &User, budget_ids: &[Uuid]) -> laravel::Result<HashMap<Uuid, Value>> {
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
