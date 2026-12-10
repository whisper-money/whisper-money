//! `AccountController::show`: an account's own page, with what its type adds to it (a property's
//! equity and mortgage, a loan's amortization, a credit card's statement and usage) and, deferred,
//! its whole ledger.

use laravel::inertia::{self, Page, Prop, props};
use laravel::model::ModelList;
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::civil::Date;
use serde_json::{Map, Value};

use crate::enums::AccountType;
use crate::http::handlers::transactions::with_split_sibling_columns;
use crate::models::concerns::{Archivable, SoftDeletes};
use crate::models::{
    Account, AccountBalance, AccountPolicy, AutomationRule, Bank, Category, Label, LoanDetail, Transaction, User,
};
use crate::services::credit_cards::CreditCardStatements;
use crate::services::loan_amortization::{self, LoanTerms};

/// The account as `toArray()` writes it, merged with the details its type has, and its ledger,
/// newest first, deferred so the page paints before it (an empty list for a type without one).
///
/// Partial: the app shell's lists (`accounts`, `categories`, `banks`, `labels`,
/// `automationRules`) are sent as lazy page props, worked out on every full visit. PHP shares them
/// from `HandleInertiaRequests` as once props keyed by `UserCollectionVersions`' fingerprints
/// (B8), so the client keeps them between visits.
// @parity route:GET /accounts/{account} partial
// @parity inertia:Accounts/Show
pub async fn show(Authenticated(user): Authenticated<User>, mut account: Account) -> laravel::Result<Page> {
    user.authorize(AccountPolicy::view, &account).await?;

    std::slice::from_mut(&mut account).load(Account::bank).await?;
    // Serialized before any detail is loaded, as PHP's `toArray()` is: a property's own
    // `linked_loan_account_id` reads null here, its detail carries the link.
    let mut data = to_object(&account)?;
    let today = user.local_today();

    match account.r#type {
        AccountType::RealEstate => data.extend(property_fields(&user, &account, today).await?),
        AccountType::Loan => {
            if let Some(detail) = account.loan_detail().first().await? {
                data.insert("loan_detail".to_owned(), loan_detail_data(&detail, today).await?);
            }
        }
        _ => {}
    }
    data.extend(CreditCardStatements::default().present_for(&account, &user).await?);

    let transactions = if account.r#type.has_transaction_ledger() {
        inertia::defer(async move || ledger(&account).await)
    } else {
        Prop::value(Value::Array(Vec::new()))
    };

    Ok(inertia::render(
        "Accounts/Show",
        // Shared props come first in PHP's page, then the controller's.
        props! {
            accounts => inertia::lazy(async move || shared_accounts(user.id).await),
            categories => inertia::lazy(async move || shared_categories(user.id).await),
            banks => inertia::lazy(async move || shared_banks(user.id).await),
            automationRules => inertia::lazy(async move || shared_automation_rules(user.id).await),
            labels => inertia::lazy(async move || shared_labels(user.id).await),
            account => data,
            transactions => transactions,
        },
    ))
}

/// A property's detail with its linked mortgage and the balances its equity is worked out from,
/// the mortgage again at the top level (with its terms) for the header's actions, and the loans it
/// could be linked to, each with its terms so the edit dialog shows them once picked.
async fn property_fields(user: &User, account: &Account, today: Date) -> laravel::Result<Map<String, Value>> {
    let mut fields = Map::new();

    if let Some(detail) = account.real_estate_detail().first().await? {
        let linked_loan = match detail.linked_loan_account_id {
            Some(_) => detail.linked_loan_account().with(Account::bank).first().await?,
            None => None,
        };

        let mut detail_fields = to_object(&detail)?;
        detail_fields.insert("linked_loan_account".to_owned(), serde_json::to_value(&linked_loan)?);
        if let Some(loan) = &linked_loan {
            detail_fields.insert(
                "current_loan_balance".to_owned(),
                latest_balance(loan.id, today).await?.into(),
            );
        }
        detail_fields.insert(
            "current_market_value".to_owned(),
            latest_balance(account.id, today).await?.into(),
        );
        fields.insert("real_estate_detail".to_owned(), Value::Object(detail_fields));

        if let Some(loan) = linked_loan {
            fields.insert("linked_loan_account".to_owned(), serde_json::to_value(&loan)?);
            if let Some(loan_detail) = loan.loan_detail().first().await? {
                fields.insert("loan_detail".to_owned(), loan_detail_data(&loan_detail, today).await?);
            }
        }
    }

    let available_loans = Account::query()
        .filter(
            Account::user_id.eq(user.id)
                & Account::not_archived()
                & Account::not_deleted()
                & Account::r#type.eq(AccountType::Loan),
        )
        .with((Account::bank, Account::loan_detail))
        .get()
        .await?;
    fields.insert(
        "available_loan_accounts".to_owned(),
        serde_json::to_value(available_loans)?,
    );

    Ok(fields)
}

/// The loan's terms with the payment and the months left. The payment is worked out again from
/// the latest balance over the months left, when there is one (any date, a zero reading as none),
/// and from the original terms otherwise: `loanDetailData()`.
async fn loan_detail_data(detail: &LoanDetail, today: Date) -> laravel::Result<Value> {
    let remaining_months = loan_amortization::remaining_months(detail, today);
    let last_balance = AccountBalance::query()
        .filter(AccountBalance::account_id.eq(detail.account_id))
        .order_by(AccountBalance::balance_date.desc())
        .value(AccountBalance::balance)
        .await?;

    let terms = LoanTerms::of(detail);
    let monthly_payment = LoanTerms {
        principal: last_balance.unwrap_or(terms.principal),
        term_months: match last_balance {
            Some(balance) if balance != 0 => remaining_months,
            _ => terms.term_months,
        },
        ..terms
    }
    .monthly_payment();

    let mut fields = to_object(detail)?;
    fields.insert("monthly_payment".to_owned(), monthly_payment.into());
    fields.insert("remaining_months".to_owned(), remaining_months.into());

    Ok(Value::Object(fields))
}

/// The most recent balance on or before the owner's today: 0 without one. The monthly balance
/// jobs write the 1st at 00:00 UTC, still the 31st for an American owner.
async fn latest_balance(account_id: Uuid, today: Date) -> laravel::Result<i64> {
    Ok(AccountBalance::query()
        .filter(AccountBalance::account_id.eq(account_id) & AccountBalance::balance_date.le(today))
        .order_by(AccountBalance::balance_date.desc())
        .value(AccountBalance::balance)
        .await?
        .unwrap_or(0))
}

/// Every live row of the account, newest first, with its category, labels and, for a split part,
/// the other parts.
async fn ledger(account: &Account) -> laravel::Result<Vec<Value>> {
    let mut rows = account
        .transactions()
        .with((Transaction::category, Transaction::labels))
        .order_by(Transaction::transaction_date.desc())
        .order_by(Transaction::id.desc())
        .get()
        .await?;
    Transaction::load_split_siblings(&mut rows).await?;

    rows.iter()
        .map(|row| {
            let mut fields = to_object(row)?;
            with_split_sibling_columns(&mut fields, row);
            Ok(Value::Object(fields))
        })
        .collect()
}

// The lists `HandleInertiaRequests::userCollectionProps` shares with every page of the app shell.

async fn shared_accounts(user_id: Uuid) -> laravel::Result<Vec<Value>> {
    let accounts = Account::query()
        .filter(Account::user_id.eq(user_id) & Account::not_deleted())
        .with((Account::bank, Account::real_estate_detail))
        .order_by(Account::name)
        .get()
        .await?;

    accounts.iter().map(super::listed).collect()
}

async fn shared_categories(user_id: Uuid) -> laravel::Result<Vec<Category>> {
    Category::query()
        .filter(Category::user_id.eq(user_id) & Category::not_deleted())
        .order_by(Category::name)
        .get()
        .await
}

/// `$user->banks()` is a has-many (`banks.user_id = ?`) before its `whereNull('user_id')` group,
/// so it holds the user's own banks only, unlike the public-or-own `Bank::available_for`.
async fn shared_banks(user_id: Uuid) -> laravel::Result<Vec<Bank>> {
    Bank::query()
        .filter(Bank::user_id.eq(user_id) & Bank::not_deleted())
        .order_by(Bank::name)
        .get()
        .await
}

async fn shared_automation_rules(user_id: Uuid) -> laravel::Result<Vec<AutomationRule>> {
    AutomationRule::query()
        .filter(AutomationRule::user_id.eq(user_id) & AutomationRule::not_deleted())
        .with((AutomationRule::category, AutomationRule::labels))
        .order_by(AutomationRule::priority)
        .get()
        .await
}

async fn shared_labels(user_id: Uuid) -> laravel::Result<Vec<Label>> {
    Label::query()
        .filter(Label::user_id.eq(user_id) & Label::not_deleted())
        .order_by(Label::name)
        .get()
        .await
}

/// A model's `toArray()`, to add fields to.
fn to_object(model: &impl serde::Serialize) -> laravel::Result<Map<String, Value>> {
    match serde_json::to_value(model)? {
        Value::Object(fields) => Ok(fields),
        other => Err(laravel::Error::msg(format!(
            "a model serialized as {other}, not an object"
        ))),
    }
}
