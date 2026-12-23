//! `App\Services\AccountWriteService`: creating and editing an account, with its opening balance
//! and the detail its type carries (see [`account_details`]).
//!
//! Its callers are the settings forms, the public API and the MCP write tools.

use laravel::db;
use laravel::model::{Fill, create};
use laravel::str::Uuid;
use laravel::validation::Sometimes;

use super::account_details::{self, CreditCardChanges, DateReadAs, LoanDetailFields, RealEstateDetailFields};
use crate::enums::AccountType;
use crate::models::{Account, AccountBalance, User};
use crate::services::account_user_currency;
use crate::services::budget_transactions::BudgetTransactions;
use crate::support::php_time::Moment;

/// What a new account is made from, already validated.
pub struct NewAccount {
    pub name: String,
    pub bank_id: Option<Uuid>,
    pub currency_code: String,
    pub r#type: AccountType,
    pub balance: Option<i64>,
    pub invested_amount: Option<i64>,
    /// The space to open it in: the owner's current one when `None`.
    pub space_id: Option<Uuid>,
    /// Only for a credit card: its limit and statement dates.
    pub credit_card: CreditCardChanges,
    /// Only for a real estate account.
    pub real_estate: Option<RealEstateDetailFields>,
    /// The moment a property's value is drawn from, when it isn't the purchase day stored: the
    /// API stores the date as MySQL reads it and draws from the moment `Carbon::parse` reads.
    pub purchase_drawn_from: Option<Moment>,
    /// Only for a loan account.
    pub loan: Option<LoanDetailFields>,
    /// The property a new loan is the mortgage of.
    pub linked_real_estate_account_id: Option<Uuid>,
}

/// The account's own columns an edit may change, already validated: only those sent change.
#[derive(Fill)]
#[fills(Account)]
pub struct AccountChanges {
    pub name: Sometimes<String>,
    pub bank_id: Sometimes<Option<Uuid>>,
    pub currency_code: Sometimes<String>,
    pub r#type: Sometimes<AccountType>,
    pub ownership_percentage: Sometimes<i8>,
    pub ownership_applies_to_balance: Sometimes<bool>,
}

/// The detail an edit carries for the account's type, already validated. A property or a loan
/// never has a field cleared, so only what is sent filled in is here. With a property's purchase
/// date or a loan's start date comes how Eloquent reads it, when known (see [`DateReadAs`]).
pub enum DetailChanges {
    None,
    RealEstate(RealEstateDetailFields, DateReadAs),
    Loan(LoanDetailFields, DateReadAs),
    CreditCard(CreditCardChanges),
}

/// Creates the account, its opening balance, the detail its type carries and the balance history
/// they imply, and makes the first account's currency the user's own, in one transaction:
/// `create()`. A history older than twelve months is queued once the transaction commits.
///
/// # Errors
///
/// Fails when the database can't be written.
pub async fn create(user: &User, form: NewAccount) -> laravel::Result<Account> {
    let today = user.local_today();

    let account = db::transaction(async |_| {
        let account = create!(Account {
            user_id: user.id,
            space_id: form.space_id,
            name: &form.name,
            bank_id: form.bank_id,
            currency_code: &form.currency_code,
            r#type: form.r#type,
        })
        .await?;

        let balance = form.balance.filter(|_| account.r#type.has_balance());
        let invested_amount = form
            .invested_amount
            .filter(|_| account.r#type.supports_invested_amount());
        if let Some(opening) = balance.or(invested_amount) {
            create!(AccountBalance {
                account_id: account.id,
                balance_date: today,
                balance: opening,
                invested_amount: invested_amount,
            })
            .await?;
        }

        match account.r#type {
            AccountType::RealEstate => {
                if let Some(fields) = form.real_estate {
                    account_details::create_real_estate_detail(&account, fields, balance, form.purchase_drawn_from)
                        .await?;
                }
            }
            AccountType::Loan => {
                if let Some(fields) = form.loan {
                    account_details::create_loan_detail(&account, fields, balance).await?;
                }
                account_details::link_property(&account, form.linked_real_estate_account_id).await?;
            }
            AccountType::CreditCard => {
                account_details::sync_credit_card_detail(&account, form.credit_card).await?;
            }
            _ => {}
        }

        account_user_currency::sync_from_first_account(user, &account).await?;

        Ok(account)
    })
    .await?;

    Ok(account)
}

/// Writes the edit to the account's own columns and to the detail of its type: `update()`. Returns
/// the loan terms still missing when a loan without a detail gets only some of them, which are
/// then written nowhere.
///
/// A new ownership share re-weighs the budget snapshots that already counted the account, as the
/// PHP model's `updated` hook does (`Account::booted()`).
///
/// # Errors
///
/// Fails when the database can't be written.
pub async fn update(
    account: &mut Account,
    changes: AccountChanges,
    details: DetailChanges,
) -> laravel::Result<Vec<&'static str>> {
    // @parity listener:closure:eloquent.updated: App\Models\Account@app/Models/Account.php
    // @parity observer:App\Models\Account::updated
    let share_before = account.ownership_percentage;
    account.update().fill(changes).await?;
    if account.ownership_percentage != share_before {
        BudgetTransactions::default().reweigh_account_snapshots(account).await?;
    }

    match (account.r#type, details) {
        (AccountType::RealEstate, DetailChanges::RealEstate(fields, read_as)) => {
            account_details::sync_real_estate_detail(account, fields, read_as).await?;
            Ok(Vec::new())
        }
        (AccountType::Loan, DetailChanges::Loan(fields, read_as)) => {
            account_details::sync_loan_detail(account, fields, read_as).await
        }
        (AccountType::CreditCard, DetailChanges::CreditCard(changes)) => {
            account_details::sync_credit_card_detail(account, changes).await?;
            Ok(Vec::new())
        }
        _ => Ok(Vec::new()),
    }
}
