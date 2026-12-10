//! `App\Services\AccountWriteService`: creating and editing an account, with its opening balance
//! and the detail its type carries (see [`account_details`]).
//!
//! The MCP write tools, the service's other caller, aren't ported yet.

use laravel::db;
use laravel::model::{Fill, create};
use laravel::str::Uuid;
use laravel::validation::Sometimes;

use super::account_details::{self, CreditCardChanges, LoanDetailFields, RealEstateDetailFields};
use crate::enums::AccountType;
use crate::models::concerns::SoftDeletes;
use crate::models::{Account, AccountBalance, User};

/// What a new account is made from, already validated.
pub struct NewAccount {
    pub name: String,
    pub bank_id: Option<Uuid>,
    pub currency_code: String,
    pub r#type: AccountType,
    pub balance: Option<i64>,
    pub invested_amount: Option<i64>,
    /// Only for a type without a balance: `None` when the request left it out.
    pub credit_limit: Sometimes<Option<i64>>,
    /// Only for a real estate account.
    pub real_estate: Option<RealEstateDetailFields>,
    /// Only for a loan account.
    pub loan: Option<LoanDetailFields>,
    /// The property a new loan is the mortgage of.
    pub linked_real_estate_account_id: Option<Uuid>,
}

/// The account's own columns an edit may change, already validated.
#[derive(Fill)]
#[fills(Account)]
pub struct AccountChanges {
    pub name: String,
    pub bank_id: Sometimes<Option<Uuid>>,
    pub currency_code: String,
    pub r#type: AccountType,
    pub ownership_percentage: Sometimes<i8>,
    pub ownership_applies_to_balance: Sometimes<bool>,
}

/// The detail a settings edit carries for the account's type, already validated. A settings edit
/// never clears a detail field, so only what it sends filled in is here.
pub enum DetailChanges {
    None,
    RealEstate(RealEstateDetailFields),
    Loan(LoanDetailFields),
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
                    account_details::create_real_estate_detail(&account, fields, balance).await?;
                }
            }
            AccountType::Loan => {
                if let Some(fields) = form.loan {
                    account_details::create_loan_detail(&account, fields, balance).await?;
                }
                account_details::link_property(&account, form.linked_real_estate_account_id).await?;
            }
            AccountType::CreditCard => {
                let changes = CreditCardChanges {
                    credit_limit: form.credit_limit,
                    ..CreditCardChanges::default()
                };
                account_details::sync_credit_card_detail(&account, changes).await?;
            }
            _ => {}
        }

        sync_currency_from_first_account(user, &account).await?;

        Ok(account)
    })
    .await?;

    Ok(account)
}

/// Writes the edit to the account's own columns and to the detail of its type: `update()`. Returns
/// the loan terms still missing when a loan without a detail gets only some of them, which are
/// then written nowhere. The form a settings edit sends a credit card carries nothing of its
/// detail.
///
/// Partial: a new ownership share doesn't re-weigh the budget snapshots that already counted the
/// account (`Account::booted()`, `BudgetTransactionService::reweighAccountSnapshots`), which
/// comes with the budgets (B9).
///
/// # Errors
///
/// Fails when the database can't be written.
pub async fn update(
    account: &mut Account,
    changes: AccountChanges,
    details: DetailChanges,
) -> laravel::Result<Vec<&'static str>> {
    account.update().fill(changes).await?;

    match (account.r#type, details) {
        (AccountType::RealEstate, DetailChanges::RealEstate(fields)) => {
            account_details::sync_real_estate_detail(account, fields).await?;
            Ok(Vec::new())
        }
        (AccountType::Loan, DetailChanges::Loan(fields)) => account_details::sync_loan_detail(account, fields).await,
        _ => Ok(Vec::new()),
    }
}

/// The user's first account sets the currency their totals are shown in:
/// `AccountUserCurrencyService::syncFromFirstAccount()`.
async fn sync_currency_from_first_account(user: &User, account: &Account) -> laravel::Result<()> {
    let accounts = Account::query()
        .filter(Account::user_id.eq(user.id) & Account::not_deleted())
        .count()
        .await?;
    let currency_code = account.currency_code.to_uppercase();
    if accounts != 1 || user.currency_code == currency_code {
        return Ok(());
    }

    User::query()
        .filter(User::id.eq(user.id))
        .update()
        .currency_code(currency_code)
        .await?;

    Ok(())
}
