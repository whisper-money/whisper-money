//! `App\Services\AccountWriteService`: creating and editing an account, with its opening balance
//! and the detail its type carries.
//!
//! Partial: a real estate or loan account gets no detail row, no link to its property and no
//! balance history (`createRealEstateDetail`, `createLoanDetail`, `syncLoanDetail` and the
//! historical balance generators and jobs), which come with the detail routes (B3). The MCP write
//! tools, the service's other caller, aren't ported either.

use laravel::db;
use laravel::model::{Fill, create};
use laravel::str::Uuid;
use laravel::validation::Sometimes;

use crate::enums::{AccountType, StatementFrequency};
use crate::models::concerns::SoftDeletes;
use crate::models::{Account, AccountBalance, CreditCardDetail, User};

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

/// Creates the account, its opening balance and its credit card detail, and makes the first
/// account's currency the user's own, in one transaction: `create()`.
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

        if account.r#type == AccountType::CreditCard
            && let Sometimes::Present(credit_limit) = form.credit_limit
        {
            sync_credit_limit(&account, credit_limit).await?;
        }

        sync_currency_from_first_account(user, &account).await?;

        Ok(account)
    })
    .await?;

    Ok(account)
}

/// Writes the edit to the account's own columns: `update()`. Only a real estate, loan or credit
/// card account does more in PHP, and the form a settings edit sends a credit card carries
/// nothing of its detail.
///
/// Partial: a new ownership share doesn't re-weigh the budget snapshots that already counted the
/// account (`Account::booted()`, `BudgetTransactionService::reweighAccountSnapshots`), which
/// comes with the budgets (B9).
///
/// # Errors
///
/// Fails when the database can't be written.
pub async fn update(account: &mut Account, changes: AccountChanges) -> laravel::Result<()> {
    account.update().fill(changes).await?;

    Ok(())
}

/// Sets a new card's limit: `syncCreditCardDetail()` with only `credit_limit`, which is all a new
/// account's form carries. A cleared limit leaves no row behind.
async fn sync_credit_limit(account: &Account, credit_limit: Option<i64>) -> laravel::Result<()> {
    let Some(credit_limit) = credit_limit else {
        return Ok(());
    };

    create!(CreditCardDetail {
        account_id: account.id,
        credit_limit: credit_limit,
        statement_frequency: StatementFrequency::default(),
    })
    .await?;

    Ok(())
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
