//! `App\Http\Controllers\SavingsGoalController`: a savings goal's page and its writes. The goals
//! are listed on the budgets page.

mod form;

use laravel::db::{self, col};
use laravel::inertia::{self, Page, props};
use laravel::model::ModelList;
use laravel::prelude::*;
use laravel::str::Uuid;
use serde_json::{Map, Value, json};

use self::form::Form;
use crate::enums::SavingsGoalKind;
use crate::http::handlers::list_items;
use crate::http::handlers::transactions::{Lists, with_split_sibling_columns, without_account_detail};
use crate::jobs::ReassignTransactionsToBudgets;
use crate::models::concerns::{Archivable, SoftDeletes};
use crate::models::{Account, Label, SavingsGoal, SavingsGoalPolicy, Space, Transaction, User, php_date};
use crate::rules::laravel_uuid;
use crate::services::savings_goals::periods::{self, Targets};
use crate::services::savings_goals::{self, GoalChanges, NewGoal, monthly};

/// The link dialog's first window of recent transactions, which its load-more link widens.
const RECENT_TRANSACTIONS_LIMIT: i64 = 50;

/// How far the load-more link may widen the window.
const RECENT_TRANSACTIONS_MAX: i64 = 500;

#[laravel::query]
pub struct Window {
    recent: Option<String>,
}

// @parity form-request:App\Http\Requests\StoreSavingsGoalRequest
// @parity route:POST /savings-goals
pub async fn store(Authenticated(mut user): Authenticated<User>, request: Request) -> laravel::Result<Redirect> {
    let space = user.active_space().await?;
    user.load(User::setting).await?;
    let mut form = Form::read(&request, &user)?;
    let today = laravel::now().date();

    let name = form.name(true, None).await?;
    let kind = form.kind();
    let mut target = GoalChanges::default();
    let mut count_current_balance = false;
    if kind == SavingsGoalKind::Monthly {
        form.monthly_target(true, &mut target);
        // Checked as `boolean`; what it asks for is the account `auto_tag_needs_account` wants.
        form.boolean("auto_tag");
        form.auto_tag_needs_account();
    } else {
        form.one_off_target(true, today, &mut target);
        count_current_balance = form.boolean("count_current_balance").unwrap_or(false);
    }
    let account_id = form.auto_tag_account(space.id, None).await?;
    form.finish()?;
    let auto_tag_account = account_or_404(&user, &space, account_id).await?;

    let goal = savings_goals::create_from_input(
        &user,
        &space,
        NewGoal {
            name: name.or_abort(422)?,
            kind,
            target_amount: target.target_amount.unwrap_or(0),
            initial_amount: target.initial_amount.unwrap_or(0),
            target_date: target.target_date.flatten(),
            monthly_target: target.monthly_target,
            notify_on_month_end_reminder: target.notify_on_month_end_reminder,
            auto_tag_account,
            count_current_balance,
        },
    )
    .await?;

    Ok(to_show(goal.id))
}

/// The goal's page: its contributions, its progress (a one-off goal's projection, or a monthly
/// goal's months), and the lists the link dialog and the transaction rows need.
// @parity route:GET /savings-goals/{savingsGoal}
// @parity inertia:savings-goals/show
pub async fn show(
    Authenticated(user): Authenticated<User>,
    mut savings_goal: SavingsGoal,
    Query(window): Query<Window>,
) -> laravel::Result<Page> {
    user.authorize(SavingsGoalPolicy::view, &savings_goal).await?;
    std::slice::from_mut(&mut savings_goal)
        .load((SavingsGoal::user, SavingsGoal::label_with_trashed, SavingsGoal::space))
        .await?;

    let transactions = tagged_transactions(&savings_goal).await?;
    let (stats, monthly) = if savings_goal.is_monthly() {
        (
            Value::Null,
            serde_json::to_value(monthly::for_goal(&savings_goal).await?)?,
        )
    } else {
        let saved = savings_goal.saved_amount_in_cents().await?;
        let earliest = transactions
            .first()
            .and_then(|row| row["transaction_date"].as_str())
            .and_then(|day| day.parse().ok());
        (
            serde_json::to_value(savings_goal.projection(saved, earliest))?,
            Value::Null,
        )
    };
    let lists = Lists::of(&user).await?;
    let limit = recent_transactions_limit(window.recent.as_deref());
    let page_user = user.clone();
    let goal_for_accounts = savings_goal.clone();
    let recent_user = user.clone();

    Ok(inertia::render(
        "savings-goals/show",
        props! {
            savingsGoal => goal_array(&savings_goal)?,
            transactions => transactions,
            stats => stats,
            monthly => monthly,
            categories => lists.categories,
            accounts => lists.accounts,
            banks => lists.banks,
            labels => lists.labels,
            autoTagAccounts => inertia::optional(async move || {
                let space: Option<Space> = goal_for_accounts.space.as_ref().cloned();
                match space {
                    Some(space) => savings_goals::auto_tag_accounts(&page_user, &space, Some(&goal_for_accounts)).await,
                    None => Ok(Vec::new()),
                }
            }),
            currencyCode => user.currency_code.clone(),
            recentPageSize => RECENT_TRANSACTIONS_LIMIT,
            recentTransactions => inertia::optional(async move || recent_transactions(&recent_user, limit).await),
        },
    ))
}

/// The goal's own array with its label, deleted or not, last: archiving deletes the label, and
/// the page still names it.
fn goal_array(goal: &SavingsGoal) -> laravel::Result<Value> {
    let mut array = serde_json::to_value(goal)?;
    if let Some(fields) = array.as_object_mut() {
        fields.shift_remove("space");
        fields.insert(
            "label".to_owned(),
            serde_json::to_value(goal.label_with_trashed.as_ref())?,
        );
    }

    Ok(array)
}

/// The transactions carrying the goal's label, oldest first, each with its join
/// row as `pivot`, what a row renders and, for a part of a split, its other parts.
async fn tagged_transactions(goal: &SavingsGoal) -> laravel::Result<Vec<Value>> {
    let Some(label_id) = goal.label_id else {
        return Ok(Vec::new());
    };

    #[derive(db::FromRow)]
    struct Link {
        transaction_id: Uuid,
        created_at: Option<laravel::time::Timestamp>,
        updated_at: Option<laravel::time::Timestamp>,
    }
    let links: Vec<Link> = db::table("label_transaction")
        .filter(col("label_id").eq(label_id))
        .select(["transaction_id", "created_at", "updated_at"])
        .get()
        .await?;
    let ids: Vec<Uuid> = links.iter().map(|link| link.transaction_id).collect();
    if ids.is_empty() {
        return Ok(Vec::new());
    }

    let mut transactions =
        with_row_relations(Transaction::query().filter(Transaction::id.is_in(ids) & Transaction::not_deleted()))
            .order_by(Transaction::transaction_date)
            .get()
            .await?;
    Transaction::load_labels(&mut transactions).await?;
    // Without them, merging a part back from this page would offer "0 splits" of nothing.
    Transaction::load_split_siblings(&mut transactions).await?;

    transactions
        .iter()
        .map(|transaction| {
            let link = links.iter().find(|link| link.transaction_id == transaction.id);
            let pivot = json!({
                "label_id": label_id,
                "transaction_id": transaction.id,
                "created_at": link.and_then(|link| link.created_at).map(php_date::format),
                "updated_at": link.and_then(|link| link.updated_at).map(php_date::format),
            });
            let mut row = row(transaction)?;
            if let Some(fields) = row.as_object_mut() {
                let relations: Vec<(String, Value)> = ["account", "category", "labels"]
                    .iter()
                    .filter_map(|key| fields.shift_remove(*key).map(|value| ((*key).to_owned(), value)))
                    .collect();
                fields.insert("pivot".to_owned(), pivot);
                fields.extend(relations);
                with_split_sibling_columns(fields, transaction);
            }
            Ok(row)
        })
        .collect()
}

/// The user's latest transactions for the link dialog, as wide a window as it asked for.
async fn recent_transactions(user: &User, limit: i64) -> laravel::Result<Vec<Value>> {
    let mut transactions =
        with_row_relations(Transaction::query().filter(Transaction::user_id.eq(user.id) & Transaction::not_deleted()))
            .order_by(Transaction::transaction_date.desc())
            .order_by(Transaction::created_at.desc())
            .limit(u64::try_from(limit).unwrap_or(50))
            .get()
            .await?;
    Transaction::load_labels(&mut transactions).await?;

    transactions.iter().map(row).collect()
}

/// `['account.bank', 'category']`; [`Transaction::load_labels`] reads the labels. The account's
/// property detail only feeds its appended `linked_loan_account_id`, and is dropped from the row.
fn with_row_relations(query: db::Builder<Transaction>) -> db::Builder<Transaction> {
    query.with((
        Transaction::account.with((Account::bank, Account::real_estate_detail)),
        Transaction::category,
    ))
}

fn row(transaction: &Transaction) -> laravel::Result<Value> {
    let mut row = serde_json::to_value(transaction)?;
    if let Some(fields) = row.as_object_mut() {
        without_account_detail(fields);
    }

    Ok(row)
}

/// The window the dialog asked for, clamped; anything unusable is the first page
/// (`$request->integer('recent')`).
fn recent_transactions_limit(recent: Option<&str>) -> i64 {
    let requested = recent.map_or(0, php_intval);
    if requested < 1 {
        RECENT_TRANSACTIONS_LIMIT
    } else {
        requested.min(RECENT_TRANSACTIONS_MAX)
    }
}

/// PHP's `intval()` of a string: its leading integer, 0 without one.
fn php_intval(text: &str) -> i64 {
    let text = text.trim_start();
    let (sign, digits) = match text.strip_prefix('-') {
        Some(rest) => (-1, rest),
        None => (1, text.strip_prefix('+').unwrap_or(text)),
    };
    let leading: String = digits.chars().take_while(char::is_ascii_digit).collect();

    leading.parse::<i64>().map_or(0, |value| sign * value)
}

// @parity form-request:App\Http\Requests\SyncSavingsGoalTransactionsRequest
// @parity route:PUT /savings-goals/{savingsGoal}/transactions
pub async fn sync_transactions(
    Authenticated(user): Authenticated<User>,
    mut savings_goal: SavingsGoal,
    request: Request,
) -> laravel::Result<Redirect> {
    let input: Map<String, Value> = request.parse()?;
    // A form body can't carry an empty list: `['transaction_ids' => []]` arrives as a form with no
    // field at all, which is unlinking them all.
    let sent_as_form = !request.header("content-type").is_some_and(|kind| kind.contains("json"));
    let empty = Value::Array(Vec::new());
    let field = input
        .get("transaction_ids")
        .or((sent_as_form && input.is_empty()).then_some(&empty));
    let ids = transaction_ids(field)?;
    user.authorize(SavingsGoalPolicy::update, &savings_goal).await?;
    std::slice::from_mut(&mut savings_goal).load(SavingsGoal::user).await?;

    let label = match savings_goal.label_id {
        Some(label_id) => {
            Label::query()
                .filter(Label::id.eq(label_id) & Label::not_deleted())
                .first()
                .await?
        }
        None => None,
    };
    let Some(label) = label else {
        return Ok(to_show(savings_goal.id));
    };

    let owned: Vec<Uuid> = Transaction::query()
        .filter(Transaction::user_id.eq(user.id) & Transaction::id.is_in(ids) & Transaction::not_deleted())
        .pluck(Transaction::id)
        .await?;
    let links = || db::table("label_transaction").filter(col("label_id").eq(label.id));
    let current: Vec<Uuid> = links().pluck("transaction_id").await?;
    let detached: Vec<Uuid> = current.iter().copied().filter(|id| !owned.contains(id)).collect();
    let attached: Vec<Uuid> = owned.iter().copied().filter(|id| !current.contains(id)).collect();
    if !detached.is_empty() {
        links()
            .filter(col("transaction_id").is_in(detached.clone()))
            .delete()
            .await?;
    }
    let now = laravel::now().timestamp();
    for transaction_id in &attached {
        db::table("label_transaction")
            .insert(db::values! {
                id: laravel::str::uuid7(),
                label_id: label.id,
                transaction_id: *transaction_id,
                created_at: now,
                updated_at: now,
            })
            .await?;
    }

    if savings_goal.is_monthly() && !savings_goal.is_archived() {
        periods::advance(&mut Targets::default(), &savings_goal).await?;
    }

    let touched: Vec<Uuid> = attached.into_iter().chain(detached).collect();
    if !touched.is_empty() {
        ReassignTransactionsToBudgets {
            transaction_ids: touched,
            notify: false,
        }
        .dispatch()
        .await?;
    }

    Ok(to_show(savings_goal.id))
}

/// `present|array` with each id a `uuid`.
fn transaction_ids(value: Option<&Value>) -> laravel::Result<Vec<Uuid>> {
    let mut errors = laravel::validation::InvalidInput::new();
    let ids = match value {
        None => {
            errors.add("transaction_ids", "The transaction ids field must be present.");
            Vec::new()
        }
        Some(list @ (Value::Array(_) | Value::Object(_))) => list_items(list)
            .into_iter()
            .enumerate()
            .filter_map(|(index, item)| {
                let id = item.as_str().and_then(laravel_uuid);
                if id.is_none() {
                    errors.add(
                        format!("transaction_ids.{index}"),
                        format!("The transaction_ids.{index} field must be a valid UUID."),
                    );
                }
                id
            })
            .collect(),
        Some(_) => {
            errors.add("transaction_ids", "The transaction ids field must be an array.");
            Vec::new()
        }
    };

    if errors.is_empty() { Ok(ids) } else { Err(errors.into()) }
}

// @parity form-request:App\Http\Requests\UpdateSavingsGoalCountingRequest
// @parity route:PUT /savings-goals/{savingsGoal}/counting
pub async fn update_counting(
    Authenticated(user): Authenticated<User>,
    mut savings_goal: SavingsGoal,
    request: Request,
) -> laravel::Result<Redirect> {
    let allowed = user.can(SavingsGoalPolicy::update, &savings_goal).await?
        && !savings_goal.is_monthly()
        && !savings_goal.is_archived();
    if !allowed {
        return Err(laravel::abort(403));
    }
    std::slice::from_mut(&mut savings_goal)
        .load((SavingsGoal::user, SavingsGoal::space))
        .await?;
    let space = savings_goal.space.as_ref().cloned().or_abort(404)?;

    let mut form = Form::read(&request, &user)?;
    let account_id = form.auto_tag_account(space.id, Some(&savings_goal)).await?;
    let count_balance = form.boolean("count_current_balance").unwrap_or(false);
    form.finish()?;

    let account = account_or_404(&user, &space, account_id).await?;
    savings_goals::change_counting(&mut savings_goal, account, count_balance).await?;

    Ok(to_show(savings_goal.id))
}

// @parity form-request:App\Http\Requests\UpdateSavingsGoalRequest
// @parity route:PATCH /savings-goals/{savingsGoal}
pub async fn update(
    Authenticated(user): Authenticated<User>,
    mut savings_goal: SavingsGoal,
    request: Request,
) -> laravel::Result<Redirect> {
    let mut form = Form::read(&request, &user)?;
    let mut changes = GoalChanges {
        name: form.name(false, savings_goal.label_id).await?,
        ..GoalChanges::default()
    };
    form.same_kind(&savings_goal);
    if savings_goal.is_monthly() {
        form.monthly_target(false, &mut changes);
    } else {
        form.one_off_target(false, laravel::now().date(), &mut changes);
    }
    form.finish()?;

    user.authorize(SavingsGoalPolicy::update, &savings_goal).await?;
    std::slice::from_mut(&mut savings_goal).load(SavingsGoal::user).await?;
    savings_goals::update(&mut savings_goal, changes).await?;

    Ok(to_show(savings_goal.id))
}

/// Archiving is one-way and freezes the goal.
// @parity route:POST /savings-goals/{savingsGoal}/archive
pub async fn archive(
    Authenticated(user): Authenticated<User>,
    mut savings_goal: SavingsGoal,
) -> laravel::Result<Redirect> {
    user.authorize(SavingsGoalPolicy::archive, &savings_goal).await?;
    std::slice::from_mut(&mut savings_goal).load(SavingsGoal::user).await?;
    savings_goals::archive(&mut savings_goal).await?;

    Ok(to_show(savings_goal.id))
}

// @parity route:DELETE /savings-goals/{savingsGoal}
pub async fn destroy(
    Authenticated(user): Authenticated<User>,
    mut savings_goal: SavingsGoal,
) -> laravel::Result<Redirect> {
    user.authorize(SavingsGoalPolicy::delete, &savings_goal).await?;
    savings_goals::delete(&mut savings_goal).await?;

    Ok(Redirect::to(laravel::url::to("/budgets")))
}

/// The account the form named, as PHP's `findOrFail` reads it: one deleted since the form
/// checked it is a 404, never a goal quietly left without its rule.
async fn account_or_404(user: &User, space: &Space, account_id: Option<Uuid>) -> laravel::Result<Option<Account>> {
    match account_id {
        Some(_) => Ok(Some(
            savings_goals::owned_account(user, space, account_id)
                .await?
                .or_abort(404)?,
        )),
        None => Ok(None),
    }
}

/// The named route, never `back()`: behind a proxy the previous URL resolves to the app's
/// internal host.
fn to_show(id: Uuid) -> Redirect {
    Redirect::to(laravel::url::to(&format!("/savings-goals/{id}")))
}
