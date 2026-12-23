//! What a real estate, loan or credit card account carries besides its balance: the parts of
//! `App\Services\AccountWriteService` that write the detail rows, the property a mortgage pays for
//! and the balance history a property or a loan starts with, plus the fields the detail routes and
//! the settings forms validate them with (`ValidatesAccountDetailRules`).

use laravel::model::{create, update};
use laravel::numeric::Decimal;
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::civil::Date;
use laravel::validation::{Rule, Rules, Sometimes, ValidatesRequest};

use crate::enums::{AccountType, PropertyType, StatementFrequency};
use crate::jobs::{GenerateHistoricalLoanBalancesJob, GenerateHistoricalRealEstateBalancesJob};
use crate::models::{Account, CreditCardDetail, LoanDetail, RealEstateDetail, User};
use crate::rules::NotBefore1900;
use crate::services::historical_balances::{self, BalanceLine};
use crate::support::dates::add_months_overflowing;
use crate::support::php_time::Moment;

/// A property's fields, each left alone unless sent: the real estate detail route's form, and what
/// the settings forms write of a real estate account (`realEstateDetailRules()`).
// @parity form-request:App\Http\Requests\UpdateRealEstateDetailRequest
#[laravel::input(fills = RealEstateDetail)]
pub struct RealEstateDetailFields {
    #[validate(required, invalid = "The selected property type is invalid.")]
    pub property_type: Sometimes<PropertyType>,
    #[validate(max_length(500))]
    pub address: Sometimes<Option<String>>,
    #[validate(min_value(0), invalid = "The purchase price field must be an integer.")]
    pub purchase_price: Sometimes<Option<i64>>,
    #[validate(
        NotBefore1900,
        today_or_before,
        invalid = "The purchase date field must be a valid date."
    )]
    pub purchase_date: Sometimes<Option<Date>>,
    #[validate(
        min_value(0),
        max_value(99_999_999.99),
        invalid = "The area value field must be a number."
    )]
    pub area_value: Sometimes<Option<Decimal>>,
    #[validate(one_of(["sqm", "sqft", "acres", "hectares"]))]
    pub area_unit: Sometimes<Option<String>>,
    /// Checked against the user's loans by the request's `rules`.
    #[validate(invalid = "The selected linked loan account id is invalid.")]
    pub linked_loan_account_id: Sometimes<Option<Uuid>>,
    #[validate(max_length(2000))]
    pub notes: Sometimes<Option<String>>,
    #[validate(min_value(-100), max_value(100), invalid = "The revaluation percentage field must be a number.")]
    pub revaluation_percentage: Sometimes<Option<Decimal>>,
}

impl ValidatesRequest for RealEstateDetailFields {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        request.authenticated().await
    }

    /// The linked loan has to be one of the user's loan accounts.
    async fn rules(&self, request: &Request, rules: Rules) -> laravel::Result<Rules> {
        let user: User = request.user().await?.or_abort(401)?;

        Ok(rules.field(
            "linked_loan_account_id",
            [Rule::exists(Account::id).filter(Account::user_id.eq(user.id) & Account::r#type.eq(AccountType::Loan))],
        ))
    }
}

impl RealEstateDetailFields {
    /// What a settings form writes of these fields: one sent empty is left alone there, not cleared.
    #[must_use]
    pub fn without_nulls(self) -> Self {
        fn sent<T>(field: Sometimes<Option<T>>) -> Sometimes<Option<T>> {
            match field {
                Sometimes::Present(Some(value)) => Sometimes::Present(Some(value)),
                _ => Sometimes::Missing,
            }
        }

        Self {
            property_type: self.property_type,
            address: sent(self.address),
            purchase_price: sent(self.purchase_price),
            purchase_date: sent(self.purchase_date),
            area_value: sent(self.area_value),
            area_unit: sent(self.area_unit),
            linked_loan_account_id: sent(self.linked_loan_account_id),
            notes: sent(self.notes),
            revaluation_percentage: sent(self.revaluation_percentage),
        }
    }

    fn has_any(&self) -> bool {
        !(self.property_type.is_missing()
            && self.address.is_missing()
            && self.purchase_price.is_missing()
            && self.purchase_date.is_missing()
            && self.area_value.is_missing()
            && self.area_unit.is_missing()
            && self.linked_loan_account_id.is_missing()
            && self.notes.is_missing()
            && self.revaluation_percentage.is_missing())
    }
}

/// A loan's terms, each left alone unless sent: the loan detail route's form
/// (`UpdateLoanDetailRequest`), and what the settings forms write of a loan account.
// @parity form-request:App\Http\Requests\UpdateLoanDetailRequest
#[laravel::input(fills = LoanDetail)]
#[validate(authenticated)]
pub struct LoanDetailFields {
    #[validate(
        required,
        min_value(0),
        max_value(100),
        invalid = "The annual interest rate field must be a number."
    )]
    pub annual_interest_rate: Sometimes<Decimal>,
    #[validate(
        required,
        min_value(1),
        max_value(600),
        invalid = "The loan term months field must be an integer."
    )]
    pub loan_term_months: Sometimes<i32>,
    #[validate(required, invalid = "The start date field must be a valid date.")]
    pub start_date: Sometimes<Date>,
    #[validate(required, min_value(0), invalid = "The original amount field must be an integer.")]
    pub original_amount: Sometimes<i64>,
}

impl LoanDetailFields {
    /// The terms a loan detail can't be created without, missing from these fields: the start date
    /// among them where nothing else gives one.
    #[must_use]
    pub fn missing_for_creation(&self, needs_start_date: bool) -> Vec<&'static str> {
        [
            ("annual_interest_rate", self.annual_interest_rate.is_missing()),
            ("loan_term_months", self.loan_term_months.is_missing()),
            ("start_date", needs_start_date && self.start_date.is_missing()),
            ("original_amount", self.original_amount.is_missing()),
        ]
        .into_iter()
        .filter_map(|(field, missing)| missing.then_some(field))
        .collect()
    }
}

fn sent_or_stored<T: Copy>(sent: &Sometimes<Option<T>>, stored: Option<T>) -> Option<T> {
    sent.present().copied().unwrap_or(stored)
}

/// The highest credit limit a card takes: far above any real card, low enough to stay clear of the
/// column's range.
pub const MAX_CREDIT_LIMIT: i64 = 1_000_000_000_000_000;

/// Why a card's statement dates don't make a cycle: `PaymentDueAfterStatementClosing`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CycleRefusal {
    DueBeforeClosing,
    DueTooLate { max_days_to_pay: i64 },
}

impl CycleRefusal {
    pub const DUE_BEFORE_CLOSING: &str = "The payment due date can't be before the statement closing date.";
    pub const DUE_TOO_LATE: &str = "The payment due date must be within :days days of the statement closing date.";

    /// A statement is charged on or after the day it closes, within the days its frequency allows.
    #[must_use]
    pub fn of(closing_date: Date, due_date: Date, frequency: StatementFrequency) -> Option<Self> {
        if due_date < closing_date {
            return Some(Self::DueBeforeClosing);
        }

        let max_days_to_pay = frequency.max_days_to_pay();
        (i64::from((due_date - closing_date).get_days()) > max_days_to_pay)
            .then_some(Self::DueTooLate { max_days_to_pay })
    }
}

/// What a request carries of a credit card's detail: a field it leaves out keeps its stored value,
/// a null clears it, except the frequency, which null leaves alone.
#[derive(Default)]
pub struct CreditCardChanges {
    pub statement_closing_date: Sometimes<Option<Date>>,
    pub payment_due_date: Sometimes<Option<Date>>,
    pub credit_limit: Sometimes<Option<i64>>,
    pub statement_frequency: Option<StatementFrequency>,
}

/// Sets what `changes` carries of a credit card's limit, statement dates and frequency: the row
/// goes once neither dates nor a limit are left: `syncCreditCardDetail()`.
///
/// # Errors
///
/// Fails when the detail can't be read or written.
pub async fn sync_credit_card_detail(account: &Account, changes: CreditCardChanges) -> laravel::Result<()> {
    let nothing_sent = changes.statement_closing_date.is_missing()
        && changes.payment_due_date.is_missing()
        && changes.credit_limit.is_missing()
        && changes.statement_frequency.is_none();
    if nothing_sent {
        return Ok(());
    }

    let stored = account.credit_card_detail().first().await?;
    let closing_date = sent_or_stored(
        &changes.statement_closing_date,
        stored.as_ref().and_then(|detail| detail.statement_closing_date),
    );
    let due_date = sent_or_stored(
        &changes.payment_due_date,
        stored.as_ref().and_then(|detail| detail.payment_due_date),
    );
    let credit_limit = sent_or_stored(
        &changes.credit_limit,
        stored.as_ref().and_then(|detail| detail.credit_limit),
    );
    let frequency = changes
        .statement_frequency
        .or(stored.as_ref().map(|detail| detail.statement_frequency))
        .unwrap_or_default();
    let is_blank = (closing_date.is_none() || due_date.is_none()) && credit_limit.is_none();

    match stored {
        Some(stored) if is_blank => stored.delete().await,
        None if is_blank => Ok(()),
        Some(mut stored) => {
            update!(stored {
                statement_closing_date: closing_date,
                payment_due_date: due_date,
                credit_limit: credit_limit,
                statement_frequency: frequency,
            })
            .await
        }
        None => {
            create!(CreditCardDetail {
                account_id: account.id,
                statement_closing_date: closing_date,
                payment_due_date: due_date,
                credit_limit: credit_limit,
                statement_frequency: frequency,
            })
            .await?;
            Ok(())
        }
    }
}

/// Writes a property's detail when the form carries any of it, and draws its value from the
/// purchase to today when both ends are known: `createRealEstateDetail()`. The value is drawn from
/// `drawn_from` when given (the moment `Carbon::parse` reads in the date sent), from the purchase
/// day otherwise.
pub(super) async fn create_real_estate_detail(
    account: &Account,
    fields: RealEstateDetailFields,
    current_value: Option<i64>,
    drawn_from: Option<Moment>,
) -> laravel::Result<()> {
    let line = match (
        fields.purchase_price.present().copied().flatten(),
        fields.purchase_date.present().copied().flatten(),
        current_value,
    ) {
        (Some(start_amount), Some(stored), Some(current_amount)) => Some(BalanceLine {
            start: drawn_from.unwrap_or(Moment::midnight(stored, 0)),
            ..BalanceLine::from_day(stored, start_amount, current_amount)
        }),
        _ => None,
    };

    if fields.has_any() {
        RealEstateDetail::create().account_id(account.id).fill(fields).await?;
    }

    let Some(line) = line else {
        return Ok(());
    };

    if let Some((from, to)) = backfill(account, line).await? {
        GenerateHistoricalRealEstateBalancesJob {
            account: account.clone(),
            purchase_price: line.start_amount,
            purchase_date: from,
            current_value: line.current_amount,
            from,
            to,
            drawn_from,
        }
        .dispatch()
        .await?;
    }

    Ok(())
}

/// A date an edit sends to a property or a loan: how Eloquent reads it (`fromDateTime()`, as
/// `Y-m-d H:i:s`), and whether MySQL stores what the cast hands it. `originalIsEquivalent()`
/// compares the reading with the stored day at midnight: PHP writes the column, and touches the
/// row, whenever the two differ, even when MySQL then stores the same day, and leaves it alone
/// when they match, even when MySQL would store another day or refuse the date.
pub struct SentDate {
    pub read_as: String,
    pub storable: bool,
}

/// The sent date of an edit, when known: the settings forms send plain days.
pub type DateReadAs = Option<SentDate>;

/// Whether PHP writes a sent date over `stored`, or `None` when how Eloquent reads it isn't known
/// and the stored day decides. Writing a date MySQL refuses fails the edit.
fn rewrites_date(sent: Option<&SentDate>, stored: Option<Date>) -> laravel::Result<Option<bool>> {
    let Some(sent) = sent else {
        return Ok(None);
    };
    let rewrites = stored.is_none_or(|day| sent.read_as != format!("{day} 00:00:00"));
    if rewrites && !sent.storable {
        laravel::abort!(500);
    }

    Ok(Some(rewrites))
}

/// Writes or creates a property's detail from an edit, which never clears a field:
/// `update()`'s `updateOrCreate`.
pub(super) async fn sync_real_estate_detail(
    account: &Account,
    mut fields: RealEstateDetailFields,
    read_as: DateReadAs,
) -> laravel::Result<()> {
    if !fields.has_any() {
        return Ok(());
    }

    match account.real_estate_detail().first().await? {
        Some(mut detail) => {
            let rewrites = match fields.purchase_date.present() {
                Some(_) => rewrites_date(read_as.as_ref(), detail.purchase_date)?,
                None => None,
            };
            if rewrites == Some(false) {
                fields.purchase_date = Sometimes::Missing;
            }
            let mut update = detail.update().fill(fields);
            if rewrites == Some(true) {
                update = update.updated_at(laravel::now());
            }
            update.await
        }
        None => {
            if fields.purchase_date.present().is_some() {
                rewrites_date(read_as.as_ref(), None)?;
            }
            RealEstateDetail::create().account_id(account.id).fill(fields).await?;
            Ok(())
        }
    }
}

/// Points the property a new mortgage pays for at it: `linkToRealEstateAccount()`.
pub(super) async fn link_property(account: &Account, property_id: Option<Uuid>) -> laravel::Result<()> {
    let Some(property_id) = property_id else {
        return Ok(());
    };

    let is_users_property = Account::query()
        .filter(
            Account::id.eq(property_id)
                & Account::user_id.eq(account.user_id)
                & Account::r#type.eq(AccountType::RealEstate)
                & Account::deleted_at.is_null(),
        )
        .exists()
        .await?;
    if !is_users_property {
        return Ok(());
    }

    RealEstateDetail::query()
        .filter(RealEstateDetail::account_id.eq(property_id))
        .update()
        .linked_loan_account_id(Some(account.id))
        .await?;

    Ok(())
}

/// Creates a loan's detail when the form carries its three terms (from the owner's today when it
/// has no start date), and draws its balance from the start to `current_balance`:
/// `createLoanDetail()`.
pub(super) async fn create_loan_detail(
    account: &Account,
    mut fields: LoanDetailFields,
    current_balance: Option<i64>,
) -> laravel::Result<()> {
    if !fields.missing_for_creation(false).is_empty() {
        return Ok(());
    }
    if fields.start_date.is_missing() {
        fields.start_date = Sometimes::Present(account.owner_today().await?);
    }

    let detail = LoanDetail::create().account_id(account.id).fill(fields).await?;
    let Some(current_balance) = current_balance else {
        return Ok(());
    };

    generate_loan_history(account, &detail, current_balance).await
}

/// Updates a loan's detail, or creates it when the account had none and the fields bring the three
/// terms: `syncLoanDetail()`. Returns the terms still missing for that, written nowhere.
pub(super) async fn sync_loan_detail(
    account: &Account,
    mut fields: LoanDetailFields,
    read_as: DateReadAs,
) -> laravel::Result<Vec<&'static str>> {
    let nothing_sent = fields.annual_interest_rate.is_missing()
        && fields.loan_term_months.is_missing()
        && fields.start_date.is_missing()
        && fields.original_amount.is_missing();
    if nothing_sent {
        return Ok(Vec::new());
    }

    if let Some(mut detail) = account.loan_detail().first().await? {
        let rewrites = match fields.start_date.present() {
            Some(_) => rewrites_date(read_as.as_ref(), Some(detail.start_date))?,
            None => None,
        };
        if rewrites == Some(false) {
            fields.start_date = Sometimes::Missing;
        }
        let mut update = detail.update().fill(fields);
        if rewrites == Some(true) {
            update = update.updated_at(laravel::now());
        }
        update.await?;
        return Ok(Vec::new());
    }

    let missing = fields.missing_for_creation(false);
    if !missing.is_empty() {
        return Ok(missing);
    }
    if fields.start_date.is_missing() {
        fields.start_date = Sometimes::Present(account.owner_today().await?);
    } else {
        rewrites_date(read_as.as_ref(), None)?;
    }
    LoanDetail::create().account_id(account.id).fill(fields).await?;

    Ok(Vec::new())
}

/// The loan's balance history from its start to `current_balance`, the last twelve months now
/// and the rest on the queue.
///
/// # Errors
///
/// Fails when the balances can't be written or the job can't be queued.
pub async fn generate_loan_history(
    account: &Account,
    detail: &LoanDetail,
    current_balance: i64,
) -> laravel::Result<()> {
    let line = BalanceLine::from_day(detail.start_date, detail.original_amount, current_balance);

    if let Some((from, to)) = backfill(account, line).await? {
        GenerateHistoricalLoanBalancesJob {
            account: account.clone(),
            original_amount: line.start_amount,
            start_date: from,
            current_balance: line.current_amount,
            from,
            to,
        }
        .dispatch()
        .await?;
    }

    Ok(())
}

/// The balance history of an account that existed before the app knew about it: writes the last
/// twelve months now, so the chart has them on the next render, and returns the older days left to
/// the queue (from the line's start day): `backfillHistoricalBalances()`.
async fn backfill(account: &Account, line: BalanceLine) -> laravel::Result<Option<(Date, Date)>> {
    let twelve_months_ago = add_months_overflowing(account.owner_today().await?, -12).first_of_month();
    let window = Moment::midnight(twelve_months_ago, 0);

    historical_balances::generate(account, line, Some(window), None).await?;

    if line.start.instant() >= window.instant() {
        return Ok(None);
    }

    Ok(Some((line.start.date().or_abort(500)?, twelve_months_ago.yesterday()?)))
}
