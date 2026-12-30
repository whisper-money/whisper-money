//! The table's bulk actions bar, over the ticked rows or every row the filters on screen match.

use std::collections::HashMap;

use laravel::db::Condition;
use laravel::numeric::Decimal;
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::validation::InvalidInput;
use serde_json::{Map, Value, json};

use super::owned_ids;
use super::writes::LABEL_NOT_OWNED;
use crate::enums::{CategorySource, CategoryType};
use crate::jobs::ReassignTransactionsToBudgets;
use crate::models::concerns::{Archivable, SoftDeletes};
use crate::models::{CategoryProvenance, Label, Transaction, User};
use crate::services::ai::override_handler::CategoryOverrideHandler;
use crate::services::budget_transactions::BudgetTransactions;
use crate::services::transaction_filters::{Checker, Source, TransactionFilters, UNCATEGORIZED};

/// What the request accepted: which rows, and what to write on them.
struct BulkUpdate {
    transaction_ids: Option<Vec<Uuid>>,
    filters: Option<TransactionFilters>,
    /// A `category_source` filter no row can hold: it isn't validated, so it matches nothing.
    matches_nothing: bool,
    category_id: Option<Option<Uuid>>,
    notes: Option<Option<String>>,
    /// `Some(None)` resets the rows to their account's share.
    ownership_percentage: Option<Option<Decimal>>,
    /// Replaces each row's labels; empty removes them all.
    label_ids: Option<Vec<String>>,
    /// Joins the labels each row carries. Never sent with `label_ids`.
    add_label_ids: Option<Vec<String>>,
}

/// Sets the category, the notes, the user's share or the labels of the ticked rows, or of every row the filters on
/// screen match. Ids naming a row that isn't the user's refuse the whole batch.
///
/// The category, the notes and the share go through one mass update (which bumps `updated_at`) and
/// the labels through the pivot, so no `TransactionUpdated` is dispatched: the budget reassignment
/// is queued instead. A new category over an AI or rule assignment is learned from first, row by
/// row, while the rows still hold the old one, and a new share re-weighs the budget snapshots at
/// once.
pub async fn update(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Response> {
    let input: Map<String, Value> = request.parse()?;
    let mut errors = InvalidInput::new();
    let form = BulkUpdate::check(&mut errors, &input, &user).await?;

    // Invalid filters select nothing (a block needs both dates): the labels are then checked as if
    // no row carried any.
    let (selection, rows) = if errors.is_empty() {
        let selection = form.selection(&user).await?;
        let mut rows = Transaction::query().filter(selection.clone());
        if [&form.label_ids, &form.add_label_ids]
            .into_iter()
            .flatten()
            .any(|ids| !ids.is_empty())
        {
            rows = rows.with(Transaction::labels_with_trashed);
        }
        (Some(selection), rows.get().await?)
    } else {
        (None, Vec::new())
    };
    let carried = labels_on_every_row(&rows);
    let labels = match &form.label_ids {
        Some(ids) => Some(check_labels(&mut errors, "label_ids", &user, ids, &carried).await?),
        None => None,
    };
    let added_labels = match &form.add_label_ids {
        Some(ids) => Some(check_labels(&mut errors, "add_label_ids", &user, ids, &carried).await?),
        None => None,
    };
    let Some(selection) = selection.filter(|_| errors.is_empty()) else {
        return Err(errors.into());
    };

    if form.transaction_ids.as_ref().is_some_and(|ids| ids.len() != rows.len()) {
        return Ok((
            StatusCode::FORBIDDEN,
            Json(json!({ "message": "Some transactions were not found or do not belong to you." })),
        )
            .into_response());
    }
    let edits_columns = form.category_id.is_some() || form.notes.is_some() || form.ownership_percentage.is_some();
    if !edits_columns && labels.is_none() && added_labels.is_none() {
        return Ok((
            StatusCode::BAD_REQUEST,
            Json(json!({ "message": "No update data provided." })),
        )
            .into_response());
    }

    if let Some(category_id) = form.category_id {
        let mut overrides = CategoryOverrideHandler::default();
        for row in &rows {
            overrides.record(row, category_id).await?;
        }
    }
    if edits_columns {
        let mut edit = Transaction::query().filter(selection).update();
        if let Some(category_id) = form.category_id {
            edit = edit.fill(CategoryProvenance::by_hand(category_id));
        }
        if let Some(notes) = form.notes {
            edit = edit.notes(notes);
        }
        if let Some(share) = &form.ownership_percentage {
            edit = edit.ownership_percentage(share.clone());
        }
        edit.await?;
    }
    if form.ownership_percentage.is_some() {
        BudgetTransactions::default()
            .reweigh_transaction_snapshots(rows.iter().map(|row| row.id).collect())
            .await?;
    }
    if let Some(labels) = labels {
        for row in &rows {
            row.sync_labels(labels.clone()).await?;
        }
    }
    if let Some(labels) = added_labels {
        for row in &rows {
            row.add_labels(&labels).await?;
        }
    }

    ReassignTransactionsToBudgets {
        transaction_ids: rows.iter().map(|row| row.id).collect(),
        notify: false,
    }
    .dispatch()
    .await?;

    Ok(Json(json!({
        "message": "Transactions updated successfully",
        "count": rows.len(),
    }))
    .into_response())
}

impl BulkUpdate {
    /// Checks every field but the labels, which need the selection (an archived label may stay only
    /// when every selected row already carries it).
    async fn check(errors: &mut InvalidInput, input: &Map<String, Value>, user: &User) -> laravel::Result<Self> {
        let mut check = Checker::new(errors, Source::Json);

        let transaction_ids = input.get("transaction_ids").map(|value| {
            // Not `nullable`: a null list fails like any other non-list.
            if value.is_null() {
                check.fail(
                    "transaction_ids",
                    "The transaction ids field must be an array.".to_owned(),
                );
            }
            let items = check.array("transaction_ids", Some(value)).unwrap_or_default();
            if items.is_empty() {
                check.fail(
                    "transaction_ids",
                    "The transaction ids field must have at least 1 items.".to_owned(),
                );
            }
            items
                .iter()
                .enumerate()
                .filter_map(|(index, item)| {
                    let field = format!("transaction_ids.{index}");
                    if !check.required_string(&field, item) && item.is_null() {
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
            Some(Value::Object(filters)) => Some(Self::check_filters(&mut check, filters, user).await?),
            Some(Value::Array(_)) => Some(TransactionFilters {
                user_id: user.id,
                ..TransactionFilters::default()
            }),
            Some(_) => {
                check.fail("filters", "The filters field must be an array.".to_owned());
                None
            }
            None => None,
        };

        let category_id = match input.get("category_id") {
            None => None,
            Some(Value::Null) => Some(None),
            Some(value) => {
                let id = value.as_str().and_then(|id| id.parse::<Uuid>().ok());
                let owned = match id {
                    Some(id) => owned_ids("categories", user, &[id]).await?.contains(&id),
                    None => false,
                };
                if !owned {
                    check.fail(
                        "category_id",
                        "The selected category does not exist or does not belong to you.".to_owned(),
                    );
                }
                Some(id)
            }
        };

        let notes = input.get("notes").map(|value| check.string("notes", Some(value), None));

        let ownership_percentage = input
            .get("ownership_percentage")
            .map(|value| check.transaction_share("ownership_percentage", value));

        let label_ids = check_label_list(&mut check, "label_ids", input);
        let add_label_ids = check_label_list(&mut check, "add_label_ids", input);
        if label_ids.is_some() && add_label_ids.is_some() {
            check.fail(
                "add_label_ids",
                "The add label ids field cannot be sent with label ids.".to_owned(),
            );
        }

        let matches_nothing = input
            .get("filters")
            .and_then(|filters| filters.get("category_source"))
            .is_some_and(|source| {
                is_filled(source) && serde_json::from_value::<CategorySource>(source.clone()).is_err()
            });

        Ok(Self {
            transaction_ids,
            filters,
            matches_nothing,
            category_id,
            notes,
            ownership_percentage,
            label_ids,
            add_label_ids,
        })
    }

    /// The `filters.*` rules. Unlike the page's query string, lists must be arrays and categories
    /// must be UUIDs of the user's, or `uncategorized`.
    async fn check_filters(
        check: &mut Checker<'_>,
        filters: &Map<String, Value>,
        user: &User,
    ) -> laravel::Result<TransactionFilters> {
        let field = |name: &str| filters.get(name);
        let date_from = check.date("filters.date_from", field("date_from"));
        let date_to = check.date("filters.date_to", field("date_to"));
        check.dates_for_block(
            "filters.",
            field("cashflow_block"),
            field("date_from"),
            field("date_to"),
        );
        let cashflow_block = check.choice("filters.cashflow_block", field("cashflow_block"));
        let amount_min = check.number("filters.amount_min", field("amount_min"));
        let amount_max = check.number("filters.amount_max", field("amount_max"));

        let mut wants_uncategorized = false;
        let categories = check.list("filters.category_ids", field("category_ids"), |check, field, item| {
            if item == UNCATEGORIZED {
                wants_uncategorized = true;
                return None;
            }
            keyed_uuid(check, field, item)
        });
        let category_ids = owned_uuids(
            check,
            categories,
            "categories",
            user,
            "One or more filter categories do not exist or do not belong to you.",
        )
        .await?;
        let labels = check.list("filters.label_ids", field("label_ids"), keyed_uuid);
        let label_ids = owned_uuids(
            check,
            labels,
            "labels",
            user,
            "One or more filter labels do not exist or do not belong to you.",
        )
        .await?;
        let category_types: Vec<CategoryType> = check
            .array("filters.category_types", field("category_types"))
            .map(|items| {
                items
                    .iter()
                    .enumerate()
                    .filter_map(|(index, item)| check.choice(&format!("filters.category_types.{index}"), Some(item)))
                    .collect()
            })
            .unwrap_or_default();
        let account_ids = check.list("filters.account_ids", field("account_ids"), Checker::uuid);
        for name in ["search", "search_text"] {
            check.string(&format!("filters.{name}"), field(name), None);
        }

        Ok(TransactionFilters {
            user_id: user.id,
            date_from,
            date_to,
            amount_min,
            amount_max,
            category_ids: category_ids
                .iter()
                .map(Uuid::to_string)
                .chain(wants_uncategorized.then(|| UNCATEGORIZED.to_owned()))
                .collect(),
            category_types,
            account_ids,
            label_ids,
            creditor_name: check.string("filters.creditor_name", field("creditor_name"), None),
            debtor_name: check.string("filters.debtor_name", field("debtor_name"), None),
            // Not validated: applied as sent.
            category_source: field("category_source").and_then(|value| serde_json::from_value(value.clone()).ok()),
            search: check.string("filters.search", field("search"), None),
            cashflow_block,
        })
    }

    /// `selection()`: the ids when sent, otherwise what the filters match, otherwise every row;
    /// always the user's live rows.
    async fn selection(&self, user: &User) -> laravel::Result<Condition> {
        let owned = Transaction::user_id.eq(user.id) & Transaction::not_deleted();
        Ok(match (&self.transaction_ids, &self.filters) {
            (Some(ids), _) => owned & Transaction::id.is_in(ids.clone()),
            (None, Some(_)) if self.matches_nothing => owned & Transaction::id.is_in(Vec::<Uuid>::new()),
            (None, Some(filters)) => filters.matching().await?,
            (None, None) => owned,
        })
    }
}

/// Whether a value counts as filled in: `null`, `""`, `"0"`, `0`, `false` and `[]` are empty.
fn is_filled(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(flag) => *flag,
        Value::Number(number) => number.as_f64() != Some(0.0),
        Value::String(text) => !text.is_empty() && text != "0",
        Value::Array(items) => !items.is_empty(),
        Value::Object(fields) => !fields.is_empty(),
    }
}

/// The `string|uuid` rule of a list's item, with the field its errors are keyed by.
fn keyed_uuid(check: &mut Checker<'_>, field: &str, item: &Value) -> Option<(String, Uuid)> {
    Some((field.to_owned(), check.uuid(field, item)?))
}

/// The ids, which must be rows of the user's in `table`, each refused with `message`.
async fn owned_uuids(
    check: &mut Checker<'_>,
    ids: Vec<(String, Uuid)>,
    table: &str,
    user: &User,
    message: &str,
) -> laravel::Result<Vec<Uuid>> {
    let wanted: Vec<Uuid> = ids.iter().map(|(_, id)| *id).collect();
    let owned = owned_ids(table, user, &wanted).await?;
    for (field, id) in &ids {
        if !owned.contains(id) {
            check.fail(field, message.to_owned());
        }
    }

    Ok(wanted)
}

/// The labels every one of `rows` carries (deleted labels included, as the pivot holds them).
fn labels_on_every_row(rows: &[Transaction]) -> Vec<Uuid> {
    let mut counts: HashMap<Uuid, usize> = HashMap::new();
    for row in rows {
        let Some(labels) = row.labels_with_trashed.try_loaded() else {
            return Vec::new();
        };
        for label in labels {
            *counts.entry(label.id).or_default() += 1;
        }
    }

    counts
        .into_iter()
        .filter_map(|(id, count)| (count == rows.len()).then_some(id))
        .collect()
}

/// The strings of a list of labels, when `field` was sent: [`check_labels`] resolves them.
fn check_label_list(check: &mut Checker<'_>, field: &str, input: &Map<String, Value>) -> Option<Vec<String>> {
    let value = input.get(field)?;
    let items = check.array(field, Some(value)).unwrap_or_default();

    Some(
        items
            .iter()
            .enumerate()
            .map(|(index, item)| {
                check.required_string(&format!("{field}.{index}"), item);
                item.as_str().unwrap_or_default().to_owned()
            })
            .collect(),
    )
}

/// The labels the ids sent as `list` name, refused one by one, each under its own key: it must be one of the user's
/// (deleted ones included, as `exists` counts them), and not archived unless `carried` already
/// holds it.
async fn check_labels(
    errors: &mut InvalidInput,
    list: &str,
    user: &User,
    ids: &[String],
    carried: &[Uuid],
) -> laravel::Result<Vec<Uuid>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let parsed: Vec<Option<Uuid>> = ids.iter().map(|id| id.parse().ok()).collect();
    let owned = Label::query()
        .filter(Label::user_id.eq(user.id) & Label::id.is_in(parsed.iter().flatten().copied().collect::<Vec<_>>()))
        .get()
        .await?;

    let mut labels = Vec::with_capacity(ids.len());
    for (index, id) in parsed.into_iter().enumerate() {
        let field = format!("{list}.{index}");
        let Some(label) = id.and_then(|id| owned.iter().find(|label| label.id == id)) else {
            errors.add(field, LABEL_NOT_OWNED);
            continue;
        };
        if label.is_archived() && !carried.contains(&label.id) {
            errors.add(field, label.archived_message());
            continue;
        }
        labels.push(label.id);
    }

    Ok(labels)
}
