//! The `accounts` table: `App\Models\Account`.
//!
//! Left to the tasks that port what it needs (TODO):
//! - the `updated` hook that reweighs the budgets' snapshots of the account when its ownership
//!   share changes (`BudgetTransactionService::reweighAccountSnapshots`, B9).

use laravel::model::{BelongsTo, Draft, Faker, HasMany, HasOne, Hooks, IntoCreate, create, factory, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;
use laravel::time::civil::Date;
use serde::ser::{Serialize, SerializeMap, Serializer};

use crate::enums::{AccountType, TransactionSource};
use crate::models::concerns::{self, Archivable, BelongsToSpace, SoftDeletes};
use crate::models::{
    AccountBalance, AccountImportConfig, Bank, BankingConnection, CreditCardDetail, LoanDetail, RealEstateDetail,
    Space, Transaction, User, php_date,
};

/// A row of `accounts`: a bank account, card, loan, investment or property the user tracks.
///
/// It serializes as the PHP model's `toArray()` does (see [`AccountArray`]): the hidden columns
/// left out, `linked_loan_account_id` appended, then the loaded relations.
///
/// The PHP model soft-deletes: a query must add [`SoftDeletes::not_deleted`] itself.
/// Its relations to soft-deleting models leave deleted rows out, as the PHP scope does, except
/// `user`: an account always has its owner.
#[model(hooks)]
#[serde(into = "AccountArray")]
pub struct Account {
    pub id: Uuid,
    pub user_id: Uuid,
    pub name: String,
    pub bank_id: Option<Uuid>,
    pub currency_code: String,
    pub r#type: AccountType,
    #[default]
    pub position: u32,
    #[default]
    pub hidden_on_dashboard: bool,
    pub archived_at: Option<Timestamp>,
    #[default]
    pub ownership_percentage: i8,
    #[default]
    pub ownership_applies_to_balance: bool,
    pub banking_connection_id: Option<Uuid>,
    pub external_account_id: Option<String>,
    pub transactions_paginate_before: Option<Date>,
    pub iban: Option<String>,
    pub linked_at: Option<Timestamp>,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
    pub deleted_at: Option<Timestamp>,
    pub space_id: Option<Uuid>,
    pub import_id: Option<Uuid>,

    #[belongs_to]
    pub user: BelongsTo<User>,
    #[belongs_to]
    pub space: BelongsTo<Option<Space>>,
    #[belongs_to(filter = Bank::not_deleted())]
    pub bank: BelongsTo<Option<Bank>>,
    #[belongs_to(filter = BankingConnection::not_deleted())]
    pub banking_connection: BelongsTo<Option<BankingConnection>>,
    #[has_many]
    pub balances: HasMany<AccountBalance>,
    #[has_many]
    pub import_configs: HasMany<AccountImportConfig>,
    #[has_one]
    pub real_estate_detail: HasOne<Option<RealEstateDetail>>,
    #[has_one]
    pub loan_detail: HasOne<Option<LoanDetail>>,
    #[has_one]
    pub credit_card_detail: HasOne<Option<CreditCardDetail>>,
    #[has_many(filter = Transaction::not_deleted())]
    pub transactions: HasMany<Transaction>,
}

impl Hooks for Account {
    // @parity listener:closure:eloquent.creating: App\Models\Account@app/Models/Concerns/BelongsToSpace.php
    async fn creating(draft: &mut Draft<Self>) -> laravel::Result<()> {
        concerns::fill_default_space(draft).await
    }
}

impl BelongsToSpace for Account {
    const USER_ID: laravel::model::Column<Self, Uuid> = Self::user_id;
    const SPACE_ID: laravel::model::Column<Self, Option<Uuid>> = Self::space_id;
}

/// Archived accounts are left out of the accounts page and of every picker that points new data
/// at an account, but stay in the balance history. Unlike a budget's, an account's archive can be
/// undone.
impl Archivable for Account {
    const ARCHIVED_AT: laravel::model::Column<Self, Option<Timestamp>> = Self::archived_at;
}

impl SoftDeletes for Account {
    const DELETED_AT: laravel::model::Column<Self, Option<Timestamp>> = Self::deleted_at;
}

impl Account {
    /// Whether movements can be typed or imported into it by hand: not archived, not fed by a
    /// bank connection, and a type that keeps a ledger at all.
    #[must_use]
    pub fn accepts_manual_movements(&self) -> bool {
        !self.is_archived() && self.banking_connection_id.is_none() && self.r#type.has_transaction_ledger()
    }

    /// Whether the account was already archived at `moment`: from then on it contributes nothing
    /// to a figure built from the balance history.
    #[must_use]
    pub fn is_archived_on(&self, moment: Timestamp) -> bool {
        self.archived_at.is_some_and(|archived_at| moment >= archived_at)
    }

    /// The owner's share of an amount held in this account, in the same minor units, rounded half
    /// away from zero as PHP's `round` does.
    #[must_use]
    pub fn share_of_amount(&self, amount: i64) -> i64 {
        let percentage = i64::from(self.ownership_percentage);
        if percentage >= 100 {
            return amount;
        }

        #[allow(
            clippy::cast_precision_loss,
            clippy::cast_possible_truncation,
            reason = "minor units fit an f64"
        )]
        let share = ((amount * percentage) as f64 / 100.0).round() as i64;

        share
    }

    /// The real estate detail's linked loan, appended to the JSON as `linked_loan_account_id`:
    /// `None` unless `real_estate_detail` was loaded, so serializing never needs a query.
    #[must_use]
    pub fn linked_loan_account_id(&self) -> Option<Uuid> {
        self.real_estate_detail
            .try_loaded()
            .and_then(Option::as_ref)
            .and_then(|detail| detail.linked_loan_account_id)
    }

    /// The last four characters of the IBAN, all a screen ever shows of it (`iban_tail`).
    #[must_use]
    pub fn iban_tail(&self) -> Option<&str> {
        self.iban.as_deref().map(|iban| {
            iban.char_indices()
                .rev()
                .nth(3)
                .map_or(iban, |(start, _)| &iban[start..])
        })
    }

    /// The date it is for the account's owner: the day a balance written "today" belongs to. The
    /// app's today (UTC) for an owner that no longer exists.
    ///
    /// # Errors
    ///
    /// Fails when the owner can't be read.
    pub async fn owner_today(&self) -> laravel::Result<Date> {
        let owner = User::query()
            .filter(User::id.eq(self.user_id) & User::not_deleted())
            .first()
            .await?;

        Ok(owner.map_or_else(|| laravel::now().date(), |owner| owner.local_today()))
    }

    /// The most recent balance on or before the owner's today, in minor units: 0 without one.
    ///
    /// # Errors
    ///
    /// Fails when the owner or the balances can't be read.
    pub async fn current_balance(&self) -> laravel::Result<i64> {
        let today = self.owner_today().await?;

        Ok(self
            .balances()
            .filter(AccountBalance::balance_date.le(today))
            .order_by(AccountBalance::balance_date.desc())
            .value(AccountBalance::balance)
            .await?
            .unwrap_or(0))
    }

    /// Whether the bank sync already holds transactions dated before `date` for this account.
    /// Only bank-sourced rows count, trashed ones included, as the sync's dedup sees them.
    ///
    /// # Errors
    ///
    /// Fails when the transactions can't be read.
    pub async fn has_synced_transactions_before(&self, date: Date) -> laravel::Result<bool> {
        Transaction::query()
            .filter(
                Transaction::account_id.eq(self.id)
                    & Transaction::source.eq(TransactionSource::EnableBanking)
                    & Transaction::transaction_date.lt(date),
            )
            .exists()
            .await
    }

    #[must_use]
    pub const fn is_connected(&self) -> bool {
        self.banking_connection_id.is_some()
    }

    #[must_use]
    pub const fn is_linked(&self) -> bool {
        self.linked_at.is_some()
    }
}

/// An [`Account`] as the PHP model's `toArray()` writes it: the visible columns in the table's
/// order, the appended `linked_loan_account_id`, then each loaded relation.
///
/// Relation aggregates (`with_count`) aren't written: add them when a page needs one.
pub struct AccountArray(Account);

impl From<Account> for AccountArray {
    fn from(account: Account) -> Self {
        Self(account)
    }
}

impl Serialize for AccountArray {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let account = &self.0;
        let mut map = serializer.serialize_map(None)?;
        map.serialize_entry("id", &account.id)?;
        map.serialize_entry("name", &account.name)?;
        map.serialize_entry("currency_code", &account.currency_code)?;
        map.serialize_entry("type", &account.r#type)?;
        map.serialize_entry("archived_at", &account.archived_at.map(php_date::format))?;
        map.serialize_entry("ownership_percentage", &account.ownership_percentage)?;
        map.serialize_entry("ownership_applies_to_balance", &account.ownership_applies_to_balance)?;
        map.serialize_entry("banking_connection_id", &account.banking_connection_id)?;
        map.serialize_entry("external_account_id", &account.external_account_id)?;
        map.serialize_entry("linked_at", &account.linked_at.map(php_date::format))?;
        map.serialize_entry("linked_loan_account_id", &account.linked_loan_account_id())?;

        macro_rules! loaded {
            ($($relation:ident),*) => {$(
                if let Some(related) = account.$relation.try_loaded() {
                    map.serialize_entry(stringify!($relation), &related)?;
                }
            )*};
        }
        loaded!(
            user,
            space,
            bank,
            banking_connection,
            balances,
            import_configs,
            real_estate_detail,
            loan_detail,
            credit_card_detail,
            transactions
        );

        map.end()
    }
}

// @parity policy:App\Policies\AccountPolicy
concerns::handles_user_ownership!(AccountPolicy for Account, view: owner);

/// `Database\Factories\AccountFactory`.
#[factory(Account)]
pub struct AccountFactory;

const CURRENCIES: [&str; 4] = ["USD", "EUR", "GBP", "CHF"];

impl AccountFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<Account> {
        create!(Account {
            user: User::factory(),
            name: format!("{} Account", fake.words(2)),
            bank: Bank::factory(),
            currency_code: *fake.pick(&CURRENCIES),
            r#type: *fake.pick(&AccountType::ALL),
        })
    }

    #[must_use]
    pub fn of_type(self, kind: AccountType) -> Self {
        self.state(move |account, _| account.r#type(kind))
    }

    #[must_use]
    pub fn connected(self) -> Self {
        self.state(|account, fake| {
            account
                .banking_connection(BankingConnection::factory())
                .external_account_id(fake.uuid().to_string())
        })
    }

    #[must_use]
    pub fn linked(self) -> Self {
        self.connected()
            .state(|account, _| account.linked_at(laravel::now().timestamp()))
    }

    #[must_use]
    pub fn real_estate(self) -> Self {
        self.state(|account, _| account.r#type(AccountType::RealEstate).bank_id(None::<Uuid>))
    }

    #[must_use]
    pub fn loan(self) -> Self {
        self.of_type(AccountType::Loan)
    }

    #[must_use]
    pub fn credit_card(self) -> Self {
        self.of_type(AccountType::CreditCard)
    }

    /// Any type of account that has a balance, which a credit card does not.
    #[must_use]
    pub fn with_balance(self) -> Self {
        self.state(|account, fake| {
            let with_balance: Vec<AccountType> =
                AccountType::ALL.into_iter().filter(|kind| kind.has_balance()).collect();
            account.r#type(*fake.pick(&with_balance))
        })
    }

    #[must_use]
    pub fn archived(self) -> Self {
        self.state(|account, _| account.archived_at(laravel::now().timestamp()))
    }
}
