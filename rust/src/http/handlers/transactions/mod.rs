//! `App\Http\Controllers\TransactionController`: the transactions page and the page that sorts the
//! uncategorized ones, the single-row writes ([`writes`]), the bulk edits ([`bulk`]), splits
//! ([`split`]) and the CSV export ([`export`]).

pub mod analysis;
pub mod api;
pub mod bulk;
pub mod categorize;
pub mod export;
pub mod re_evaluate_rules;
pub mod split;
pub mod writes;

pub use writes::{destroy, store, update};

use laravel::inertia::{self, Page, props};
use laravel::model::update;
use laravel::prelude::*;
use laravel::time::civil::Date;
use serde_json::{Value, json};

use crate::enums::RuleOrigin;
use crate::http::handlers::accounts;
use crate::jobs::ai::ClassifyRecurringChargesJob;
use crate::models::concerns::SoftDeletes;
use crate::models::{Account, AutomationRule, Bank, Category, Label, Transaction, User};
use crate::services::ai::gate;
use crate::services::forecast::recurring;
use crate::services::transaction_filters::ListQuery;
use crate::services::transaction_totals::{self, summarize};
use crate::support::money::php_json_float;

/// A page of the list, newest first, with what each row shows (its account and bank, category,
/// labels and the parts of its split), the day totals of the days it touches and, for a filtered
/// list, the deferred summary of every matching row. Serving rows newer than the last visit moves
/// the visit's marker up to them. The "Recurring charges"
/// panel, deferred once per visit, whose charges nobody classified yet go to the AI.
// @parity route:GET /transactions
// @parity inertia:transactions/index
pub async fn index(request: Request) -> laravel::Result<Page> {
    let mut user: User = request.user().await?.or_abort(401)?;
    let ListQuery { filters, per_page } = ListQuery::from_request(&request, user.id).await?;
    let matching = filters.matching().await?;
    let last_visit_at = user.transactions_last_visited_at;

    let page = with_row_relations(Transaction::query().filter(matching.clone()))
        .order_by(Transaction::transaction_date.desc())
        .order_by(Transaction::id.desc())
        .cursor_paginate(per_page.unwrap_or(50))
        .await?
        .with_query_string();
    let mut rows = page.items().to_vec();
    Transaction::load_split_siblings(&mut rows).await?;

    let newest_served = rows.iter().filter_map(|row| row.created_at).max();
    if let Some(newest) = newest_served
        && last_visit_at.is_none_or(|last| newest > last)
    {
        update!(user {
            transactions_last_visited_at: Some(newest),
        })
        .await?;
    }

    let days: Vec<Date> = rows.iter().map(|row| row.transaction_date).collect();
    let rows = rows.iter().map(row_json).collect::<laravel::Result<Vec<_>>>()?;
    let mut transactions = serde_json::to_value(&page)?;
    transactions["data"] = Value::Array(rows);

    let currency = user.currency_code.clone();
    let has_ai_consent = user.has_active_ai_consent().await?;
    let lists = Lists::of(&user).await?;
    let automation_rules = AutomationRule::query()
        .filter(AutomationRule::user_id.eq(user.id) & AutomationRule::not_deleted())
        .with((AutomationRule::category, AutomationRule::labels))
        .order_by(AutomationRule::priority)
        .get()
        .await?;
    let summary_currency = currency.clone();
    let summary_filters = filters.clone();
    let mut panel_user = user.clone();

    Ok(inertia::render(
        "transactions/index",
        props! {
            transactions => transactions,
            dayTotals => inertia::lazy(async move || transaction_totals::for_days(matching, &days, &currency).await),
            filterSummary => if filters.narrows() {
                inertia::defer(async move || summarize(&summary_filters, &summary_currency).await)
            } else {
                inertia::null()
            },
            appliedFilters => filters.applied(),
            categories => lists.categories,
            accounts => lists.accounts,
            banks => lists.banks,
            labels => lists.labels,
            automationRules => automation_rules,
            hasAiConsent => has_ai_consent,
            aiConsentPromptDismissed => user.ai_consent_prompt_dismissed_at.is_some(),
            lastVisitAt => last_visit_at.map(crate::models::php_date::format),
            recurringCharges => inertia::defer(async move || {
                let space_id = panel_user.active_space().await?.id;
                recurring_charges_panel(panel_user, space_id).await
            })
            .group("recurring-charges")
            .once(),
        },
    ))
}

/// The "Recurring charges" panel's charges. For a user the AI may work for, charges nobody classified
/// yet are sent to it to tell subscriptions from fixed costs, which the next visit shows.
async fn recurring_charges_panel(user: User, space_id: laravel::str::Uuid) -> laravel::Result<Value> {
    let charges = recurring::present(&user, space_id).await?;
    let unclassified = charges["charges"]
        .as_array()
        .is_some_and(|charges| charges.iter().any(|charge| charge["kindSource"].is_null()));
    if unclassified && gate::categorization_allows(&user).await? {
        ClassifyRecurringChargesJob::dispatch_for(user, space_id).await?;
    }

    Ok(charges)
}

/// The relations every row of the list carries.
pub(crate) fn with_row_relations(query: laravel::db::Builder<Transaction>) -> laravel::db::Builder<Transaction> {
    query.with((
        Transaction::account.with((Account::bank, Account::real_estate_detail)),
        Transaction::category,
        Transaction::labels,
        Transaction::categorized_by_rule,
    ))
}

/// A row as the list holds it: the model's array with `ai_categorized` and the share that applies
/// (`effective_ownership_percentage`) appended, the rule that
/// categorized it as only its `id` and `origin`, and a split part's siblings as only what the table
/// reads of them (`SPLIT_SIBLING_COLUMNS`).
pub(crate) fn row_json(transaction: &Transaction) -> laravel::Result<Value> {
    let mut row = serde_json::to_value(transaction)?;
    let Some(fields) = row.as_object_mut() else {
        return Ok(row);
    };

    fields.insert("ai_categorized".to_owned(), json!(transaction.ai_categorized()));
    fields.insert(
        "effective_ownership_percentage".to_owned(),
        php_json_float(transaction.ownership_share().percentage()),
    );
    if let Some(rule) = transaction.categorized_by_rule.try_loaded() {
        let rule: Option<&AutomationRule> = rule.as_ref();
        let origin: Option<RuleOrigin> = rule.map(|rule| rule.origin);
        fields.insert(
            "categorized_by_rule".to_owned(),
            rule.map_or(Value::Null, |rule| json!({ "id": rule.id, "origin": origin })),
        );
    }
    without_account_detail(fields);
    with_split_sibling_columns(fields, transaction);

    Ok(row)
}

/// Narrows a split part's loaded siblings to the columns PHP selects of them
/// (`SPLIT_SIBLING_COLUMNS`): all the table reads. They go last, as PHP loads them after the
/// row's other relations.
pub(crate) fn with_split_sibling_columns(row: &mut serde_json::Map<String, Value>, transaction: &Transaction) {
    if let Some(siblings) = transaction.split_siblings.try_loaded() {
        let siblings: Vec<Value> = siblings
            .iter()
            .map(|sibling| {
                json!({
                    "id": sibling.id,
                    "split_parent_id": sibling.split_parent_id,
                    "category_id": sibling.category_id,
                    "amount": sibling.amount,
                })
            })
            .collect();
        row.shift_remove("split_siblings");
        row.insert("split_siblings".to_owned(), Value::Array(siblings));
    }
}

/// Drops the row's account's real estate detail: it is only loaded for the account's appended
/// `linked_loan_account_id`, and PHP hides the relation itself (as [`accounts::listed`] does).
pub(crate) fn without_account_detail(row: &mut serde_json::Map<String, Value>) {
    if let Some(account) = row.get_mut("account").and_then(Value::as_object_mut) {
        account.remove("real_estate_detail");
    }
}

/// What both pages list for the pickers: the user's categories, accounts (with their bank), the
/// banks of those accounts and their labels, each by name.
pub(crate) struct Lists {
    pub categories: Vec<Category>,
    pub accounts: Vec<Value>,
    pub banks: Vec<Bank>,
    pub labels: Vec<Label>,
}

impl Lists {
    pub(crate) async fn of(user: &User) -> laravel::Result<Self> {
        let categories = Category::query()
            .filter(Category::user_id.eq(user.id) & Category::not_deleted())
            .order_by(Category::name)
            .get()
            .await?;
        let accounts = Account::query()
            .filter(Account::user_id.eq(user.id) & Account::not_deleted())
            .with((Account::bank, Account::real_estate_detail))
            .order_by(Account::name)
            .get()
            .await?;
        let labels = Label::query()
            .filter(Label::user_id.eq(user.id) & Label::not_deleted())
            .order_by(Label::name)
            .get()
            .await?;

        Ok(Self {
            categories,
            accounts: accounts.iter().map(accounts::listed).collect::<laravel::Result<_>>()?,
            banks: banks_of(&accounts),
            labels,
        })
    }
}

/// The banks behind the accounts, each once: the pages look no other up, and the public ones run to
/// thousands.
fn banks_of(accounts: &[Account]) -> Vec<Bank> {
    let mut banks: Vec<Bank> = Vec::new();
    for bank in accounts.iter().filter_map(|account| account.bank.as_ref()) {
        if !banks.iter().any(|known| known.id == bank.id) {
            banks.push(bank.clone());
        }
    }
    banks.sort_by(|left, right| left.name.cmp(&right.name));

    banks
}

/// Which of `ids` are rows of the user's in `table`, deleted ones included (the `exists` rule).
pub(crate) async fn owned_ids(
    table: &str,
    user: &User,
    ids: &[laravel::str::Uuid],
) -> laravel::Result<Vec<laravel::str::Uuid>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }

    laravel::db::table(table)
        .filter(laravel::db::col("user_id").eq(user.id) & laravel::db::col("id").is_in(ids.to_vec()))
        .pluck::<laravel::str::Uuid>("id")
        .await
}
