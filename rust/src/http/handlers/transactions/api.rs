//! `App\Http\Controllers\Api\TransactionController`, its read side, behind the session under
//! `/api`: the rows, one row by id, what the page's filters match, the estimates a file would
//! double count and the rows a file already holds; and `bulkUpdate`, the client's batch rewrite of
//! descriptions and notes.

use std::collections::HashSet;

use laravel::db::{self, col};
use laravel::pagination::SimplePaginator;
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::civil::Date;
use laravel::validation::{InvalidInput, Sometimes};
use serde_json::{Value, json};

use super::{row_json, with_row_relations};
use crate::http::handlers::api_v1::input::{self, ApiInput, Rule, Validator, int_value, cast_to_string};
use crate::http::handlers::private;
use crate::models::concerns::SoftDeletes;
use crate::models::{Account, Transaction, TransactionPolicy, User};
use crate::services::transaction_duplicates::{self, held_rows};
use crate::services::transaction_filters::ListQuery;
use crate::services::transaction_totals::summarize;

#[laravel::query]
pub struct RowsQuery {
    account_id: Option<String>,
    per_page: Option<String>,
}

/// A page of the user's rows with their labels, at most 100. Narrowed to one account they come
/// newest first; otherwise in the database's order, as PHP leaves them.
// @parity route:GET /api/transactions
pub async fn index(
    Authenticated(user): Authenticated<User>,
    Query(query): Query<RowsQuery>,
) -> laravel::Result<Json<SimplePaginator<Transaction>>> {
    let per_page = query.per_page.as_deref().map_or(100, leading_integer).clamp(1, 100);
    let mut rows = Transaction::query()
        .filter(Transaction::user_id.eq(user.id) & Transaction::not_deleted())
        .with(Transaction::labels);
    if let Some(account_id) = query.account_id.filter(|id| !id.is_empty() && id != "0") {
        rows = rows
            // Compared as text, as PHP does: any value, even one that isn't a UUID, narrows the list.
            .filter(db::col("transactions.account_id").eq(account_id))
            .order_by(Transaction::transaction_date.desc())
            .order_by(Transaction::id.desc());
    }

    Ok(Json(
        rows.simple_paginate(u64::try_from(per_page).unwrap_or(100)).await?,
    ))
}

/// One of the user's rows as the transactions table holds it, for an edit dialog opened by id.
// @parity route:GET /api/transactions/{transaction}
pub async fn show(Authenticated(user): Authenticated<User>, transaction: Transaction) -> laravel::Result<Response> {
    user.authorize(TransactionPolicy::update, &transaction).await?;

    let mut rows = with_row_relations(Transaction::query().filter(Transaction::id.eq(transaction.id)))
        .get()
        .await?;
    Transaction::load_split_siblings(&mut rows).await?;
    let row = row_json(rows.first().or_abort(404)?)?;

    Ok(private(Json(json!({ "data": row })).into_response()))
}

/// How many rows the page's filters match, for the export dialog.
// @parity route:GET /api/transactions/count
pub async fn count(request: Request) -> laravel::Result<Json<Value>> {
    let user: User = request.user().await?.or_abort(401)?;
    let ListQuery { filters, .. } = ListQuery::from_request(&request, user.id).await?;
    let count = Transaction::query().filter(filters.matching().await?).count().await?;

    Ok(Json(json!({ "count": count })))
}

/// What the rows a filter set matches add up to, applied or not yet.
// @parity route:GET /api/transactions/summary
pub async fn summary(request: Request) -> laravel::Result<Response> {
    let user: User = request.user().await?.or_abort(401)?;
    let ListQuery { filters, .. } = ListQuery::from_request(&request, user.id).await?;

    Ok(private(
        Json(summarize(&filters, &user.currency_code).await?).into_response(),
    ))
}

#[laravel::query]
pub struct EstimatesQuery {
    account_id: Option<Value>,
    months: Option<Value>,
}

/// The estimates already on the account in the months a file about to be imported covers, which
/// the importer offers to delete (`EstimateTransactions::inMonths`).
// @parity route:GET /api/transactions/estimates
// @parity form-request:App\Http\Requests\Api\IndexEstimateTransactionsRequest
pub async fn estimates(
    Authenticated(user): Authenticated<User>,
    Query(query): Query<EstimatesQuery>,
) -> laravel::Result<Json<Value>> {
    let (account_id, months) = estimates_input(&query)?;
    let account = owned_account(&user, &account_id).await?;
    let (Some(first), Some(last)) = (months.iter().min(), months.iter().max()) else {
        return Ok(Json(json!({ "data": [] })));
    };

    let rows = Transaction::query()
        .filter(
            Transaction::estimates()
                & Transaction::not_deleted()
                & Transaction::account_id.eq(account.id)
                & Transaction::transaction_date.between(*first, last.last_of_month()),
        )
        .order_by(Transaction::transaction_date)
        .get()
        .await?;
    let data: Vec<Value> = rows
        .iter()
        .filter(|row| months.contains(&row.transaction_date.first_of_month()))
        .map(|row| {
            json!({
                "id": row.id,
                "description": row.description,
                "transaction_date": row.transaction_date.to_string(),
                "amount": row.amount,
                "currency_code": row.currency_code,
            })
        })
        .collect();

    Ok(Json(json!({ "data": data })))
}

/// `IndexEstimateTransactionsRequest`: the account's id and the months, as `Y-m`, at most 240.
fn estimates_input(query: &EstimatesQuery) -> laravel::Result<(String, Vec<Date>)> {
    let mut errors = InvalidInput::new();
    let account_id = query.account_id.as_ref().and_then(Value::as_str).unwrap_or_default();
    if account_id.is_empty() {
        errors.add("account_id", "The account id field is required.");
    } else if account_id.parse::<Uuid>().is_err() {
        errors.add("account_id", "The account id field must be a valid UUID.");
    }

    let mut months = Vec::new();
    // `months[0]=…` arrives as an object keyed by position.
    let listed = match &query.months {
        Some(Value::Object(items)) => Some(Value::Array(items.values().cloned().collect())),
        other => other.clone(),
    };
    match &listed {
        None | Some(Value::Null) => {
            errors.add("months", "The months field is required.");
        }
        Some(Value::Array(items)) if items.len() > 240 => {
            errors.add("months", "The months field must not have more than 240 items.");
        }
        Some(Value::Array(items)) => {
            for (index, item) in items.iter().enumerate() {
                let month = item
                    .as_str()
                    .filter(|text| text.len() == 7)
                    .and_then(|text| format!("{text}-01").parse::<Date>().ok());
                match month {
                    Some(month) => months.push(month),
                    None => {
                        errors.add(
                            format!("months.{index}"),
                            format!("The months.{index} field must match the format Y-m."),
                        );
                    }
                }
            }
        }
        Some(_) => {
            errors.add("months", "The months field must be an array.");
        }
    }

    if !errors.is_empty() {
        return Err(errors.into());
    }

    Ok((account_id.to_owned(), months))
}

/// `CheckDuplicateTransactionsRequest`.
// @parity form-request:App\Http\Requests\Api\CheckDuplicateTransactionsRequest
fn validate_duplicates(input: &ApiInput) -> laravel::Result<()> {
    Validator::new(input)
        .field("account_id", &[Rule::Required, Rule::Check(&input::uuid)])
        .field("transactions", &[Rule::Required, Rule::Array, Rule::Max(10_000)])
        .wildcard(
            "transactions.*.transaction_date",
            &[
                Rule::Required,
                Rule::Check(&input::date),
                Rule::Check(&input::storable_date),
            ],
        )
        .wildcard("transactions.*.amount", &[Rule::Required, Rule::Integer])
        .wildcard("transactions.*.description", &[Rule::Required, Rule::String])
        .wildcard(
            "transactions.*.external_id",
            &[Rule::Nullable, Rule::String, Rule::Max(255)],
        )
        .finish()
}

/// One row of a file about to be imported, as the matcher reads it.
struct IncomingRow {
    /// The first ten characters of the date sent, compared as text with the days held.
    day: String,
    amount: i64,
    description: String,
    external_id: Option<String>,
}

impl IncomingRow {
    fn of(row: &Value) -> Self {
        let text = |field: &str| row.get(field).map(cast_to_string).unwrap_or_default();
        let date = text("transaction_date");

        Self {
            day: String::from_utf8_lossy(&date.as_bytes()[..date.len().min(10)]).into_owned(),
            amount: row.get("amount").map(int_value).unwrap_or_default(),
            description: text("description"),
            external_id: Some(text("external_id")).filter(|id| !id.is_empty()),
        }
    }
}

/// Which of a file's rows the account already holds, one flag per row in order
/// (`TransactionDuplicateMatcher::flag`): the same day, the exact amount and the description
/// it arrived with, compared without case and with collapsed whitespace, or an external id the
/// account holds.
// @parity route:POST /api/transactions/check-duplicates
pub async fn check_duplicates(
    Authenticated(user): Authenticated<User>,
    mut request: Request,
) -> laravel::Result<Json<Value>> {
    let input = ApiInput::read(&mut request).await?;
    validate_duplicates(&input)?;
    let account = owned_account(&user, input.text("account_id").unwrap_or_default()).await?;
    let rows: Vec<IncomingRow> = input.list("transactions").into_iter().map(IncomingRow::of).collect();
    let days = || rows.iter().map(|row| row.day.as_str());
    let held: HashSet<String> = match (days().min(), days().max()) {
        (Some(from), Some(to)) => {
            // PHP bounds its query with the text itself, and MySQL makes of it what it can.
            held_rows(account.id, None)
                .filter(col("transactions.transaction_date").between(from.to_owned(), to.to_owned()))
                .get()
                .await?
                .iter()
                .map(|row| transaction_duplicates::key(row.transaction_date, row.amount, row.source_text()))
                .collect()
        }
        _ => HashSet::new(),
    };
    let external_ids: Vec<String> = rows.iter().filter_map(|row| row.external_id.clone()).collect();
    let held_external_ids: HashSet<String> = if external_ids.is_empty() {
        HashSet::new()
    } else {
        held_rows(account.id, None)
            .filter(Transaction::external_transaction_id.is_in(external_ids))
            .pluck(Transaction::external_transaction_id)
            .await?
            .into_iter()
            .flatten()
            .collect()
    };

    let duplicates: Vec<bool> = rows
        .iter()
        .map(|row| {
            row.external_id
                .as_ref()
                .is_some_and(|id| held_external_ids.contains(id))
                || held.contains(&transaction_duplicates::key(&row.day, row.amount, &row.description))
        })
        .collect();

    // Under the rows' own keys, as `array_map` keeps them.
    let duplicates = match input.get("transactions") {
        Some(Value::Object(sent)) => sent
            .keys()
            .cloned()
            .zip(duplicates.into_iter().map(Value::from))
            .collect(),
        _ => json!(duplicates),
    };

    Ok(Json(json!({ "duplicates": duplicates })))
}

/// One of the user's live accounts, a not-found otherwise (`$user->accounts()->findOrFail()`).
async fn owned_account(user: &User, id: &str) -> laravel::Result<Account> {
    let Ok(id) = id.parse::<Uuid>() else {
        laravel::abort!(404);
    };

    Account::query()
        .filter(Account::id.eq(id) & Account::user_id.eq(user.id) & Account::not_deleted())
        .first()
        .await?
        .or_abort(404)
}

/// PHP's `(int)` on a string: its leading integer, 0 when there is none.
fn leading_integer(text: &str) -> i64 {
    let text = text.trim_start();
    let (sign, digits) = match text.strip_prefix('-') {
        Some(rest) => (-1, rest),
        None => (1, text.strip_prefix('+').unwrap_or(text)),
    };
    let end = digits.find(|char: char| !char.is_ascii_digit()).unwrap_or(digits.len());

    digits[..end].parse::<i64>().map_or(0, |number| sign * number)
}

/// One item of `Api\BulkUpdateTransactionRequest`.
#[laravel::input]
pub struct TextUpdate {
    #[validate(required, uuid)]
    id: String,
    description: Sometimes<String>,
    notes: Sometimes<Option<String>>,
}

/// `Api\BulkUpdateTransactionRequest`.
// @parity form-request:App\Http\Requests\Api\BulkUpdateTransactionRequest
#[laravel::input]
#[validate(authenticated)]
pub struct UpdateTexts {
    #[validate(required, min_items(1), max_items(50))]
    transactions: Vec<TextUpdate>,
}

/// Rewrites the description and notes of up to 50 of the user's rows, the client's way of storing
/// back the decrypted text.
///
/// PHP's current behaviour, kept on purpose (reported, to be fixed on `main` first): the write goes
/// through the query builder, so `updated_at` stays as it was; an item with nothing but its id ends
/// the request in a `500` (the earlier items already written); and a batch naming one row twice is
/// refused as if it held someone else's.
// @parity route:PATCH /api/transactions/bulk
pub async fn bulk_update(
    Authenticated(user): Authenticated<User>,
    Valid(form): Valid<UpdateTexts>,
) -> laravel::Result<Response> {
    let ids: Vec<Uuid> = form
        .transactions
        .iter()
        .filter_map(|item| item.id.parse().ok())
        .collect();
    let owned = Transaction::query()
        .filter(Transaction::user_id.eq(user.id) & Transaction::not_deleted() & Transaction::id.is_in(ids.clone()))
        .count()
        .await?;
    if usize::try_from(owned).ok() != Some(form.transactions.len()) {
        return Err(laravel::abort_with(
            403,
            "Some transactions do not belong to the authenticated user.",
        ));
    }

    for item in form.transactions {
        let mut values = db::Values::new();
        let mut columns = 0;
        if let Sometimes::Present(description) = item.description {
            // The decrypted text is what the row arrived as, not a rename.
            values = values
                .set("description", description.clone())
                .set("source_description", description);
            columns += 1;
        }
        if let Sometimes::Present(notes) = item.notes {
            values = values.set("notes", notes);
            columns += 1;
        }
        if columns == 0 {
            return Err(laravel::Error::msg("an UPDATE with an empty SET, which MySQL rejects"));
        }
        db::table("transactions")
            .filter(col("id").eq(item.id) & col("user_id").eq(user.id))
            .update(values)
            .await?;
    }

    Ok(Json(json!({ "message": "Transactions updated successfully." })).into_response())
}
