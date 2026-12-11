//! `App\Http\Controllers\BudgetController`: the budgets index (the Planning list, budgets and
//! savings goals together), a budget's page and its writes, through [`budgets`].

use std::collections::HashMap;

use laravel::inertia::{self, Page, props};
use laravel::model::ModelList;
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::validation::{InvalidInput, Rule, Rules, Sometimes, ValidatesRequest, ValidationError};
use serde_json::{Map, Value};

use crate::enums::BudgetPeriodType;
use crate::http::handlers::list_items;
use crate::http::handlers::transactions::{Lists, owned_ids, with_split_sibling_columns, without_account_detail};
use crate::models::concerns::{Archivable, SoftDeletes};
use crate::models::{Account, Budget, BudgetPeriod, BudgetPolicy, BudgetTransaction, SavingsGoal, Transaction, User};
use crate::services::budget_periods;
use crate::services::budgets::{self, BudgetChanges, NewBudget};
use crate::services::savings_goals::{self, monthly};

const PERIOD_TYPES: [&str; 5] = ["monthly", "weekly", "biweekly", "yearly", "quarterly"];
const ROLLOVER_TYPES: [&str; 2] = ["carry_over", "reset"];
const EXPENSE_TYPES: [&str; 2] = ["fixed", "variable"];

/// `StoreBudgetRequest`'s rules. The enums are text so the start day's range, which depends on the
/// period type, is still checked when the type is not a valid one (PHP falls back to monthly);
/// the ids are text so one that isn't a UUID fails the ownership check with PHP's message.
/// [`store`] adds the ownership of `category_ids.*` and `label_ids.*` and the `after` hook.
// @parity form-request:App\Http\Requests\StoreBudgetRequest
#[laravel::input]
pub struct StoreBudget {
    #[validate(required, max_length(255))]
    name: String,
    #[validate(required, one_of("monthly", "weekly", "biweekly", "yearly", "quarterly"))]
    period_type: String,
    period_start_day: Option<i64>,
    category_ids: Option<Vec<String>>,
    label_ids: Option<Vec<String>>,
    #[validate(required, one_of("carry_over", "reset"))]
    rollover_type: String,
    #[validate(one_of("fixed", "variable"))]
    expense_type: Sometimes<String>,
    #[validate(required, min_value(0))]
    allocated_amount: i64,
    is_catch_all: Sometimes<bool>,
}

impl ValidatesRequest for StoreBudget {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        request.authenticated().await
    }

    async fn rules(&self, _request: &Request, rules: Rules) -> laravel::Result<Rules> {
        let period_type = parse(&PERIOD_TYPES, &self.period_type).unwrap_or(BudgetPeriodType::Monthly);

        Ok(start_day_rules(rules, period_type))
    }
}

/// `UpdateBudgetRequest`: every field may be left out. The start day's range follows the period
/// type sent, or the budget's own.
// @parity form-request:App\Http\Requests\UpdateBudgetRequest
#[laravel::input]
pub struct UpdateBudget {
    #[validate(max_length(255))]
    name: Sometimes<String>,
    #[validate(one_of("monthly", "weekly", "biweekly", "yearly", "quarterly"))]
    period_type: Sometimes<String>,
    period_start_day: Sometimes<Option<i64>>,
    #[validate(one_of("carry_over", "reset"))]
    rollover_type: Sometimes<String>,
    #[validate(one_of("fixed", "variable"))]
    expense_type: Sometimes<String>,
    #[validate(min_value(0))]
    allocated_amount: Sometimes<i64>,
}

impl ValidatesRequest for UpdateBudget {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        request.authenticated().await
    }

    async fn rules(&self, request: &Request, rules: Rules) -> laravel::Result<Rules> {
        let budget: Budget = request.model("budget").await?;
        let period_type = self
            .period_type
            .present()
            .and_then(|period_type| parse(&PERIOD_TYPES, period_type))
            .unwrap_or(budget.period_type);

        Ok(start_day_rules(rules, period_type))
    }
}

#[laravel::query]
pub struct PeriodQuery {
    period: Option<String>,
}

/// The Planning list: every budget (archived ones too) with the period covering today and its
/// rows, and the savings goals of both kinds.
// @parity route:GET /budgets
// @parity inertia:budgets/index
pub async fn index(Authenticated(mut user): Authenticated<User>) -> laravel::Result<Page> {
    user.load(User::setting).await?;
    let mut budgets = Budget::query()
        .filter(Budget::user_id.eq(user.id) & Budget::not_deleted())
        .with((Budget::categories, Budget::labels))
        .order_by(Budget::position)
        .order_by(Budget::name)
        .get()
        .await?;
    let periods = current_periods(&budgets, &user).await?;
    let budgets = budgets
        .iter_mut()
        .map(|budget| {
            let mut array = serde_json::to_value(&*budget)?;
            array["periods"] = Value::Array(periods.get(&budget.id).cloned().unwrap_or_default());
            Ok(array)
        })
        .collect::<laravel::Result<Vec<_>>>()?;

    let mut goals = SavingsGoal::query()
        .filter(SavingsGoal::user_id.eq(user.id) & SavingsGoal::not_deleted())
        .order_by(SavingsGoal::position)
        .order_by(SavingsGoal::name)
        .get()
        .await?;
    goals.load(SavingsGoal::label_with_trashed).await?;
    let (monthly_goals, one_off_goals): (Vec<_>, Vec<_>) = goals.into_iter().partition(SavingsGoal::is_monthly);
    let one_off = SavingsGoal::with_stats(&one_off_goals)
        .await?
        .into_iter()
        .zip(&one_off_goals)
        .map(|(mut array, goal)| {
            with_label(&mut array, goal)?;
            Ok(array)
        })
        .collect::<laravel::Result<Vec<_>>>()?;
    let presented = monthly::present(monthly_goals).await?;
    let last_month = monthly::verdicts(&presented, user.local_today().saturating_sub(1.month()));
    let monthly_goals = presented
        .iter()
        .map(|(goal, stats)| {
            let mut array = serde_json::to_value(goal)?;
            with_label(&mut array, goal)?;
            array["monthly"] = serde_json::to_value(stats)?;
            Ok(array)
        })
        .collect::<laravel::Result<Vec<_>>>()?;
    let mut accounts_user = user.clone();

    Ok(inertia::render(
        "budgets/index",
        props! {
            budgets => budgets,
            savingsGoals => one_off,
            monthlySavingsGoals => monthly_goals,
            monthlySavingsLastMonth => last_month,
            autoTagAccounts => inertia::optional(async move || {
                let space = accounts_user.active_space().await?;
                savings_goals::auto_tag_accounts(&accounts_user, &space, None).await
            }),
            savingsGoalReminderDefault => user.wants_savings_goal_reminders_by_default(),
            currencyCode => user.currency_code.clone(),
        },
    ))
}

/// The rules, the ownership of the ids and the tracking checks all report together, as PHP's
/// rules and `after` hook do.
// @parity route:POST /budgets
pub async fn store(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Redirect> {
    let input: Map<String, Value> = request.parse()?;
    let (form, mut errors) = match request.validate::<StoreBudget>().await {
        Ok(form) => (Some(form), InvalidInput::new()),
        Err(ValidationError::Invalid(errors)) => (None, errors),
        Err(ValidationError::Failed(error)) => return Err(error),
    };
    let category_ids = owned(&mut errors, &user, "category_ids", input.get("category_ids")).await?;
    let label_ids = owned(&mut errors, &user, "label_ids", input.get("label_ids")).await?;
    let is_catch_all = input.get("is_catch_all").is_some_and(php_boolean);
    check_tracking(&mut errors, &user, is_catch_all, &input).await?;
    let Some(form) = form.filter(|_| errors.is_empty()) else {
        return Err(errors.into());
    };

    let budget = budgets::create(
        &user,
        NewBudget {
            name: form.name,
            period_type: parse(&PERIOD_TYPES, &form.period_type).or_abort(422)?,
            period_start_day: form.period_start_day.and_then(|day| i32::try_from(day).ok()),
            rollover_type: parse(&ROLLOVER_TYPES, &form.rollover_type).or_abort(422)?,
            expense_type: form
                .expense_type
                .present()
                .and_then(|kind| parse(&EXPENSE_TYPES, kind))
                .unwrap_or_default(),
            is_catch_all,
        },
        form.allocated_amount,
        &category_ids,
        &label_ids,
    )
    .await?;

    Ok(to_show(budget.id))
}

/// A budget's page: the period asked for or the one covering today, with its rows, the periods
/// either side of it, and the lists the transaction rows need.
// @parity route:GET /budgets/{budget}
// @parity inertia:budgets/show
pub async fn show(
    Authenticated(user): Authenticated<User>,
    mut budget: Budget,
    Query(query): Query<PeriodQuery>,
) -> laravel::Result<Page> {
    user.authorize(BudgetPolicy::view, &budget).await?;
    budget.load_missing(Budget::user).await?;

    let viewed = period_to_view(&mut budget, query.period.as_deref()).await?;
    let today = budget.owner_today();
    let viewed_rows = period_rows(&viewed, true).await?;

    let previous = BudgetPeriod::query()
        .filter(BudgetPeriod::budget_id.eq(budget.id) & BudgetPeriod::end_date.lt(viewed.start_date))
        .order_by(BudgetPeriod::end_date.desc())
        .first()
        .await?;
    let previous = match previous {
        Some(period) => {
            let rows = period_rows(&period, false).await?;
            with_rows(&period, rows)?
        }
        None => Value::Null,
    };
    let next = BudgetPeriod::query()
        .filter(
            BudgetPeriod::budget_id.eq(budget.id)
                & BudgetPeriod::start_date.gt(viewed.end_date)
                & BudgetPeriod::start_date.le(today),
        )
        .order_by(BudgetPeriod::start_date)
        .first()
        .await?;

    std::slice::from_mut(&mut budget)
        .load((Budget::categories, Budget::labels))
        .await?;
    let lists = Lists::of(&user).await?;

    Ok(inertia::render(
        "budgets/show",
        props! {
            budget => budget,
            currentPeriod => with_rows(&viewed, viewed_rows)?,
            previousPeriod => previous,
            nextPeriod => next,
            categories => lists.categories,
            accounts => lists.accounts,
            banks => lists.banks,
            labels => lists.labels,
            currencyCode => user.currency_code.clone(),
        },
    ))
}

/// A new limit applies to the period in progress and every later one.
// @parity route:PATCH /budgets/{budget}
pub async fn update(
    Authenticated(user): Authenticated<User>,
    mut budget: Budget,
    Valid(form): Valid<UpdateBudget>,
) -> laravel::Result<Redirect> {
    user.authorize(BudgetPolicy::update, &budget).await?;

    let changes = BudgetChanges {
        name: form.name.present().cloned(),
        period_type: form.period_type.present().and_then(|kind| parse(&PERIOD_TYPES, kind)),
        period_start_day: form
            .period_start_day
            .present()
            .map(|day| day.and_then(|day| i32::try_from(day).ok())),
        rollover_type: form
            .rollover_type
            .present()
            .and_then(|kind| parse(&ROLLOVER_TYPES, kind)),
        expense_type: form.expense_type.present().and_then(|kind| parse(&EXPENSE_TYPES, kind)),
    };
    budgets::update(&mut budget, changes, form.allocated_amount.present().copied()).await?;

    Ok(to_show(budget.id))
}

// @parity route:DELETE /budgets/{budget}
pub async fn destroy(Authenticated(user): Authenticated<User>, mut budget: Budget) -> laravel::Result<Redirect> {
    user.authorize(BudgetPolicy::delete, &budget).await?;
    budgets::delete(&mut budget).await?;

    Ok(Redirect::to(laravel::url::to("/budgets")))
}

/// Archiving is one-way: the budget turns read-only and stops counting from today.
// @parity route:POST /budgets/{budget}/archive
pub async fn archive(Authenticated(user): Authenticated<User>, mut budget: Budget) -> laravel::Result<Redirect> {
    user.authorize(BudgetPolicy::archive, &budget).await?;
    budgets::archive(&mut budget).await?;

    Ok(to_show(budget.id))
}

/// The period the page shows: the one asked for (of this budget, already started), or the one
/// covering today. An archived budget falls back to its last period rather than minting one, and a
/// running one without a current period gets it, anchored on today.
async fn period_to_view(budget: &mut Budget, asked: Option<&str>) -> laravel::Result<BudgetPeriod> {
    let today = budget.owner_today();
    if let Some(asked) = asked.filter(|id| !id.is_empty() && *id != "0") {
        let id: Uuid = asked.parse().ok().or_abort(404)?;
        return BudgetPeriod::query()
            .filter(
                BudgetPeriod::id.eq(id) & BudgetPeriod::budget_id.eq(budget.id) & BudgetPeriod::start_date.le(today),
            )
            .first_or_fail()
            .await;
    }

    if let Some(current) = budget.current_period().await? {
        return Ok(current);
    }
    if budget.is_archived()
        && let Some(last) = budget
            .periods()
            .order_by(BudgetPeriod::start_date.desc())
            .first()
            .await?
    {
        return Ok(last);
    }

    budget_periods::generate_period(budget, None, Some(today), false).await
}

/// Each budget's periods covering the user's today, latest start first, with their rows.
async fn current_periods(budgets: &[Budget], user: &User) -> laravel::Result<HashMap<Uuid, Vec<Value>>> {
    let periods = BudgetPeriod::query()
        .filter(
            BudgetPeriod::budget_id.is_in(budgets.iter().map(|budget| budget.id).collect::<Vec<_>>())
                & BudgetPeriod::covering(user.local_today()),
        )
        .order_by(BudgetPeriod::start_date.desc())
        .get()
        .await?;
    let mut rows = BudgetTransaction::query()
        .filter(BudgetTransaction::budget_period_id.is_in(periods.iter().map(|period| period.id).collect::<Vec<_>>()))
        .order_by(BudgetTransaction::id)
        .get()
        .await?
        .into_iter()
        .fold(HashMap::<Uuid, Vec<Value>>::new(), |mut rows, row| {
            rows.entry(row.budget_period_id)
                .or_default()
                .push(serde_json::to_value(&row).unwrap_or_default());
            rows
        });

    let mut by_budget: HashMap<Uuid, Vec<Value>> = HashMap::new();
    for period in &periods {
        let mut array = serde_json::to_value(period)?;
        array["budget_transactions"] = Value::Array(rows.remove(&period.id).unwrap_or_default());
        by_budget.entry(period.budget_id).or_default().push(array);
    }

    Ok(by_budget)
}

/// The period's rows, each with its transaction (`null` once deleted); with what a transaction
/// row renders (its account and bank, category, labels and split siblings) when `detailed`.
async fn period_rows(period: &BudgetPeriod, detailed: bool) -> laravel::Result<Vec<Value>> {
    let rows = BudgetTransaction::query()
        .filter(BudgetTransaction::budget_period_id.eq(period.id))
        .order_by(BudgetTransaction::id)
        .get()
        .await?;
    let ids: Vec<Uuid> = rows.iter().map(|row| row.transaction_id).collect();
    let mut transactions = Transaction::query().filter(Transaction::id.is_in(ids) & Transaction::not_deleted());
    if detailed {
        transactions = transactions.with((
            Transaction::account.with((Account::bank, Account::real_estate_detail)),
            Transaction::category,
            Transaction::labels,
        ));
    }
    let mut transactions = transactions.get().await?;
    if detailed {
        Transaction::load_split_siblings(&mut transactions).await?;
    }
    let mut by_id: HashMap<Uuid, Value> = HashMap::new();
    for transaction in &transactions {
        let mut array = serde_json::to_value(transaction)?;
        if let Some(fields) = array.as_object_mut() {
            without_account_detail(fields);
            with_split_sibling_columns(fields, transaction);
        }
        by_id.insert(transaction.id, array);
    }

    rows.iter()
        .map(|row| {
            let mut array = serde_json::to_value(row)?;
            array["transaction"] = by_id.get(&row.transaction_id).cloned().unwrap_or(Value::Null);
            Ok(array)
        })
        .collect()
}

fn with_rows(period: &BudgetPeriod, rows: Vec<Value>) -> laravel::Result<Value> {
    let mut array = serde_json::to_value(period)?;
    array["budget_transactions"] = Value::Array(rows);

    Ok(array)
}

/// A listed goal's label, deleted or not (`scopeListed`).
fn with_label(array: &mut Value, goal: &SavingsGoal) -> laravel::Result<()> {
    if let Some(fields) = array.as_object_mut() {
        fields.shift_remove("space");
        fields.insert(
            "label".to_owned(),
            serde_json::to_value(goal.label_with_trashed.as_ref())?,
        );
    }

    Ok(())
}

/// The ids a list field names, each a row of the user's in the field's table, deleted ones
/// included (PHP's `exists` rule on `{field}.*`): any other is an error on `{field}.{index}`. A
/// field that isn't a list is the rules' to refuse.
async fn owned(errors: &mut InvalidInput, user: &User, field: &str, ids: Option<&Value>) -> laravel::Result<Vec<Uuid>> {
    let ids = ids.map(list_items).unwrap_or_default();
    let table = if field == "category_ids" {
        "categories"
    } else {
        "labels"
    };
    let parsed: Vec<Option<Uuid>> = ids
        .iter()
        .map(|id| id.as_str().and_then(|id| id.parse().ok()))
        .collect();
    let owned = owned_ids(table, user, &parsed.iter().flatten().copied().collect::<Vec<_>>()).await?;

    let mut valid = Vec::with_capacity(ids.len());
    for (index, id) in parsed.into_iter().enumerate() {
        match id.filter(|id| owned.contains(id)) {
            Some(id) => valid.push(id),
            None => {
                errors.add(
                    format!("{field}.{index}"),
                    format!("The selected {field}.{index} is invalid."),
                );
            }
        }
    }

    Ok(valid)
}

/// The checks of `StoreBudgetRequest::withValidator`, on the input as sent: something to watch,
/// and one running catch-all at most.
async fn check_tracking(
    errors: &mut InvalidInput,
    user: &User,
    is_catch_all: bool,
    input: &Map<String, Value>,
) -> laravel::Result<()> {
    let tracks_nothing = ["category_ids", "label_ids"]
        .iter()
        .all(|field| input.get(*field).is_none_or(php_empty));
    if !is_catch_all && tracks_nothing {
        errors.add("selection", "You must select at least one category or label.");
    }
    if is_catch_all
        && Budget::query()
            .filter(Budget::user_id.eq(user.id) & Budget::active() & Budget::is_catch_all.eq(true))
            .exists()
            .await?
    {
        errors.add("is_catch_all", "You already have a catch-all budget.");
    }

    Ok(())
}

/// PHP's `empty()` of an input value.
fn php_empty(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::Bool(flag) => !flag,
        Value::Number(number) => number.as_f64() == Some(0.0),
        Value::String(text) => text.is_empty() || text == "0",
        Value::Array(items) => items.is_empty(),
        Value::Object(fields) => fields.is_empty(),
    }
}

/// `$request->boolean()`: `FILTER_VALIDATE_BOOLEAN` of the value.
fn php_boolean(value: &Value) -> bool {
    match value {
        Value::Bool(flag) => *flag,
        Value::Number(number) => number.as_i64() == Some(1),
        Value::String(text) => matches!(text.to_ascii_lowercase().trim(), "1" | "true" | "on" | "yes"),
        _ => false,
    }
}

/// `period_start_day`'s range for the period type (`startDayRules`).
fn start_day_rules(rules: Rules, period_type: BudgetPeriodType) -> Rules {
    let range = period_type.start_day_range();

    rules.field(
        "period_start_day",
        [
            Rule::min_value(i64::from(*range.start())),
            Rule::max_value(i64::from(*range.end())),
        ],
    )
}

/// The enum case a valid form value names.
fn parse<T: serde::de::DeserializeOwned>(choices: &[&str], value: &str) -> Option<T> {
    choices
        .contains(&value)
        .then(|| serde_json::from_value(Value::String(value.to_owned())).ok())
        .flatten()
}

/// The named route, never `back()`: behind a proxy the previous URL resolves to the app's internal
/// host.
fn to_show(id: Uuid) -> Redirect {
    Redirect::to(laravel::url::to(&format!("/budgets/{id}")))
}
