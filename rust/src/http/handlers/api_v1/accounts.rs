//! `Api\V1\AccountController` with `AccountResource`, its form requests and
//! `App\Services\Accounts\AccountWriteRules`: the caller's own accounts in a space, archived ones
//! included, a credit card with its limit, statement and usage. An account is written by hand
//! here: a bank-connected one is born from the bank's consent flow in the app, and what the sync
//! owns of one stays the sync's.

use laravel::db;
use laravel::numeric::Decimal;
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::civil::{Date, date};
use laravel::validation::{InvalidInput, Sometimes};
use serde_json::{Value, json};

use super::cursor::{self, NEWEST_FIRST};
use super::input::{self, ApiInput, Rule, Validator, int_value, overflowing_ymd, php_day, php_string};
use super::{enum_from, enum_value, owned, space_of};
use crate::actions::account_details::{CreditCardChanges, LoanDetailFields, RealEstateDetailFields};
use crate::actions::accounts::{self, AccountChanges, DetailChanges, NewAccount};
use crate::currencies;
use crate::enums::{AccountType, StatementFrequency};
use crate::models::concerns::SoftDeletes;
use crate::models::{Account, CreditCardDetail, User, php_date};
use crate::rules::{laravel_uuid, strict_day};
use crate::services::credit_cards::CreditCardStatements;
use crate::space_resolver::owned_in_space;

const TYPES: &[&str] = &[
    "checking",
    "credit_card",
    "investment",
    "loan",
    "retirement",
    "real_estate",
    "savings",
    "others",
];
const PROPERTY_TYPES: &[&str] = &["residential", "commercial", "land", "vacation", "other"];
const AREA_UNITS: &[&str] = &["sqm", "sqft", "acres", "hectares"];
const STATEMENT_FREQUENCIES: &[&str] = &["monthly", "weekly"];
/// Far above any real card, low enough to stay clear of the column's range.
const MAX_CREDIT_LIMIT: i64 = 1_000_000_000_000_000;
/// Fields that would point a new account at a bank connection.
const CONNECTION_FIELDS: [&str; 3] = ["banking_connection_id", "external_account_id", "is_connected"];
const SELECTION_INVALID: &str = "The selected :attribute is invalid.";
const MISSING_LOAN_FIELDS: &str = "This account has no loan details yet, so annual_interest_rate, loan_term_months and original_amount are all needed to create them. The loan details were left alone; any other field in the same call was saved.";

/// The caller's accounts in the space, newest first.
// @parity route:GET /api/v1/accounts
pub async fn index(Authenticated(mut user): Authenticated<User>, request: Request) -> laravel::Result<Json<Value>> {
    let space = space_of(&mut user, &ApiInput::query(&request)).await?;
    let query = Account::query()
        .filter(owned_in_space::<Account>(&user, &space) & Account::not_deleted())
        .with((Account::bank, Account::credit_card_detail));
    let (accounts, has_more) = cursor::page(&request, "accounts", query, NEWEST_FIRST).await?;

    let mut data = Vec::with_capacity(accounts.len());
    for account in &accounts {
        data.push(resource(account, &user).await?);
    }

    Ok(cursor::answer(data, has_more))
}

// @parity route:GET /api/v1/accounts/{account}
pub async fn show(
    Authenticated(mut user): Authenticated<User>,
    Params(id): Params<String>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let space = space_of(&mut user, &ApiInput::query(&request)).await?;
    let query = Account::query().with((Account::bank, Account::credit_card_detail));
    let account = owned(query, &user, &space, &id).await?;

    Ok(Json(json!({ "data": resource(&account, &user).await? })))
}

/// Opens a manual account in the space, with its balance for today and the detail its type
/// carries: `201` with the account.
///
/// Partial: see [`input::date`] for the dates it refuses that PHP takes.
// @parity route:POST /api/v1/accounts partial
// @parity form-request:App\Http\Requests\Api\V1\StoreAccountRequest partial
pub async fn store(Authenticated(mut user): Authenticated<User>, mut request: Request) -> laravel::Result<Response> {
    let input = ApiInput::read(&mut request).await?;
    let kind = requested_type(&input);
    let codes = currency_codes(&user).await?;
    let lookups = Lookups::read(&user, &input).await?;

    let mut validator = Validator::new(&input);
    validator
        .field("name", &[Rule::Required, Rule::String])
        .field("type", &[Rule::Required, Rule::String, Rule::OneOf(TYPES)])
        .field("currency_code", &[Rule::Required, Rule::String, Rule::OneOf(&codes)])
        .field("bank_id", &[Rule::Nullable, Rule::Check(&lookups.bank())])
        .field("balance", &[Rule::Nullable, Rule::Integer]);
    let (property, linkable) = (lookups.linked_property(), lookups.linkable_property());
    field_if(
        &mut validator,
        kind.is_none_or(|kind| kind == AccountType::Loan),
        "linked_real_estate_account_id",
        &[
            Rule::Nullable,
            Rule::String,
            Rule::Check(&property),
            Rule::Check(&linkable),
        ],
    );
    detail_rules(&mut validator, &input, kind, true, &lookups, None);
    // The refusals are merged by field before they are added, so a later one replaces an earlier.
    let mut refusals = validator.unknown_field_refusals();
    if let Some(field) = CONNECTION_FIELDS.into_iter().find(|field| input.has(field)) {
        refusals.insert(
            field.to_owned(),
            "A bank-connected account cannot be created from here: it is born from the bank's consent flow, which only the user can go through in the Whisper Money app. Create a manual account instead, or ask the user to connect the bank themselves.".to_owned(),
        );
    }
    if input.has("balance") && kind.is_some_and(|kind| !kind.has_balance()) {
        refusals.insert(
            "balance".to_owned(),
            "A credit card has no balance: leave balance out and send credit_limit instead. What is in use of the card is worked out from its transactions.".to_owned(),
        );
    }
    for (field, message) in refusals {
        validator.add(field, message);
    }
    validator.finish()?;

    let space = space_of(&mut user, &input).await?;
    let kind = kind.or_abort(422)?;
    let form = NewAccount {
        name: text(&input, "name").unwrap_or_default(),
        bank_id: input.get("bank_id").and_then(uuid),
        currency_code: text(&input, "currency_code").unwrap_or_default(),
        r#type: kind,
        balance: input.get("balance").filter(|value| !value.is_null()).map(int_value),
        invested_amount: None,
        space_id: Some(space.id),
        credit_card: credit_card_changes(&input),
        real_estate: (kind == AccountType::RealEstate).then(|| real_estate_fields(&input)),
        loan: (kind == AccountType::Loan).then(|| loan_fields(&input)),
        linked_real_estate_account_id: input.get("linked_real_estate_account_id").and_then(uuid),
    };
    let account = Box::pin(accounts::create(&user, form)).await?;
    let account = reload(account.id).await?;

    Ok((
        StatusCode::CREATED,
        Json(json!({ "data": resource(&account, &user).await? })),
    )
        .into_response())
}

/// Changes only the fields sent. A loan that gets only some of the terms its detail is created
/// with is refused whole, nothing of the request saved.
///
/// Partial: see [`input::date`] for the dates it refuses that PHP takes.
// @parity route:PATCH /api/v1/accounts/{account} partial
// @parity form-request:App\Http\Requests\Api\V1\UpdateAccountRequest partial
pub async fn update(
    Authenticated(mut user): Authenticated<User>,
    Params(id): Params<String>,
    mut request: Request,
) -> laravel::Result<Json<Value>> {
    let input = ApiInput::read(&mut request).await?;
    let space = space_of(&mut user, &input).await?;
    let mut account = owned(Account::query(), &user, &space, &id).await?;
    let requested = requested_type(&input);
    let kind = requested.unwrap_or(account.r#type);
    let stored_card = account.credit_card_detail().first().await?;
    let codes = currency_codes(&user).await?;
    let lookups = Lookups::read(&user, &input).await?;

    let mut validator = Validator::new(&input);
    validator
        .field("name", &[Rule::Sometimes, Rule::String])
        .field("type", &[Rule::Sometimes, Rule::String, Rule::OneOf(TYPES)])
        .field("currency_code", &[Rule::Sometimes, Rule::String, Rule::OneOf(&codes)])
        .field("bank_id", &[Rule::Nullable, Rule::Check(&lookups.bank())])
        .field(
            "ownership_percentage",
            &[Rule::Sometimes, Rule::Integer, Rule::Min(1), Rule::Max(100)],
        )
        .field("ownership_applies_to_balance", &[Rule::Sometimes, Rule::Boolean]);
    detail_rules(
        &mut validator,
        &input,
        Some(kind),
        false,
        &lookups,
        stored_card.as_ref(),
    );
    validator.refuse_unknown_fields();
    if let Some((field, message)) = sync_owned_field_error(&account, &input, requested) {
        validator.add(field, message);
    }
    validator.finish()?;

    let changes = AccountChanges {
        name: filled(&input, "name", |value| value.as_str().map(str::to_owned)),
        bank_id: sent(&input, "bank_id", uuid),
        currency_code: filled(&input, "currency_code", |value| value.as_str().map(str::to_owned)),
        r#type: requested.map_or(Sometimes::Missing, Sometimes::Present),
        ownership_percentage: filled(&input, "ownership_percentage", |value| {
            i8::try_from(int_value(value)).ok()
        }),
        ownership_applies_to_balance: filled(&input, "ownership_applies_to_balance", |value| {
            Some(matches!(value, Value::Bool(true)) || php_string(value) == "1")
        }),
    };
    let details = match kind {
        AccountType::RealEstate => DetailChanges::RealEstate(real_estate_fields(&input)),
        AccountType::Loan => DetailChanges::Loan(loan_fields(&input)),
        AccountType::CreditCard => DetailChanges::CreditCard(credit_card_changes(&input)),
        _ => DetailChanges::None,
    };
    db::transaction(async |_| {
        let missing = Box::pin(accounts::update(&mut account, changes, details)).await?;
        if missing.is_empty() {
            return Ok(());
        }

        let mut invalid = InvalidInput::new();
        for field in missing {
            invalid.add(field, MISSING_LOAN_FIELDS);
        }
        Err(invalid.into())
    })
    .await?;
    let account = reload(account.id).await?;

    Ok(Json(json!({ "data": resource(&account, &user).await? })))
}

/// `AccountResource`. A credit card carries its detail, the estimate of its next charge and what
/// is in use of it, without the day-by-day series the app's chart reads.
pub(super) async fn resource(account: &Account, user: &User) -> laravel::Result<Value> {
    let mut credit_card = CreditCardStatements::default().present_for(account, user).await?;
    if let Some(Value::Object(usage)) = credit_card.get_mut("credit_card_usage") {
        usage.remove("daily");
    }
    let bank = account
        .bank
        .try_loaded()
        .and_then(Option::as_ref)
        .map(|bank| json!({ "id": bank.id, "name": bank.name }));

    Ok(json!({
        "id": account.id,
        "space_id": account.space_id,
        "name": account.name,
        "type": enum_value(account.r#type),
        "currency": account.currency_code,
        "bank": bank,
        "is_connected": account.is_connected(),
        "ownership_percentage": account.ownership_percentage,
        "ownership_applies_to_balance": account.ownership_applies_to_balance,
        "credit_card_detail": credit_card.remove("credit_card_detail").unwrap_or(Value::Null),
        "credit_card_statement": credit_card.remove("credit_card_statement").unwrap_or(Value::Null),
        "credit_card_usage": credit_card.remove("credit_card_usage").unwrap_or(Value::Null),
        "archived_at": account.archived_at.map(php_date::iso8601),
        "created_at": account.created_at.map(php_date::iso8601),
    }))
}

/// The account as written, with what its resource shows of it.
async fn reload(id: Uuid) -> laravel::Result<Account> {
    Account::query()
        .filter(Account::id.eq(id))
        .with((Account::bank, Account::credit_card_detail))
        .first()
        .await?
        .or_abort(404)
}

/// `requestedType()`: the type sent, when it is one.
fn requested_type(input: &ApiInput) -> Option<AccountType> {
    input.get("type").and_then(Value::as_str).and_then(enum_from)
}

/// `allowedCurrencyCodes()`: a user with no account yet is picking the currency their whole
/// account is reported in, so only the primary ones.
async fn currency_codes(user: &User) -> laravel::Result<Vec<&'static str>> {
    let has_accounts = Account::query()
        .filter(Account::user_id.eq(user.id) & Account::not_deleted())
        .exists()
        .await?;

    Ok(if has_accounts {
        currencies::account_codes().collect()
    } else {
        currencies::primary_codes().collect()
    })
}

/// What the rules look up in the database, read before the fields are checked.
struct Lookups {
    bank_exists: bool,
    loan_exists: bool,
    property_exists: bool,
    property_refusal: Option<&'static str>,
}

impl Lookups {
    async fn read(user: &User, input: &ApiInput) -> laravel::Result<Self> {
        let bank_exists = match input.get("bank_id").and_then(uuid) {
            Some(id) => {
                crate::models::Bank::query()
                    .filter(crate::models::Bank::id.eq(id))
                    .exists()
                    .await?
            }
            None => false,
        };
        // `exists` reads the table as it is, soft-deleted rows included.
        let owns = async |field: &str, kind: AccountType| -> laravel::Result<bool> {
            let Some(id) = input.get(field).and_then(uuid) else {
                return Ok(false);
            };
            Account::query()
                .filter(Account::id.eq(id) & Account::user_id.eq(user.id) & Account::r#type.eq(kind))
                .exists()
                .await
        };
        let loan_exists = owns("linked_loan_account_id", AccountType::Loan).await?;
        let property_exists = owns("linked_real_estate_account_id", AccountType::RealEstate).await?;

        Ok(Self {
            bank_exists,
            loan_exists,
            property_exists,
            property_refusal: property_refusal(user, input).await?,
        })
    }

    fn bank(&self) -> impl Fn(&Value) -> Option<String> {
        exists_rule(self.bank_exists)
    }

    fn linked_loan(&self) -> impl Fn(&Value) -> Option<String> {
        exists_rule(self.loan_exists)
    }

    /// `linkedRealEstateAccountRules()`'s `exists`: one of the user's properties.
    fn linked_property(&self) -> impl Fn(&Value) -> Option<String> {
        exists_rule(self.property_exists)
    }

    /// `linkedRealEstateAccountRules()`'s closure: a property with a detail to hang the link off
    /// and no loan linked yet.
    fn linkable_property(&self) -> impl Fn(&Value) -> Option<String> {
        let refusal = self.property_refusal;
        move |_| refusal.map(str::to_owned)
    }
}

/// `exists` with its lookup already made. An empty list passes it, as none of its ids is missing.
fn exists_rule(exists: bool) -> impl Fn(&Value) -> Option<String> {
    move |value| {
        let empty_list = value.as_array().is_some_and(Vec::is_empty);
        (!exists && !empty_list).then(|| SELECTION_INVALID.to_owned())
    }
}

/// Why the property a new loan names can't be linked to it, if it can't.
async fn property_refusal(user: &User, input: &ApiInput) -> laravel::Result<Option<&'static str>> {
    if !input.get("linked_real_estate_account_id").is_some_and(Value::is_string) {
        return Ok(None);
    }
    let property = match input.get("linked_real_estate_account_id").and_then(uuid) {
        Some(id) => {
            Account::query()
                .filter(
                    Account::id.eq(id)
                        & Account::user_id.eq(user.id)
                        & Account::r#type.eq(AccountType::RealEstate)
                        & Account::not_deleted(),
                )
                .first()
                .await?
        }
        None => None,
    };
    let detail = match property {
        Some(property) => property.real_estate_detail().first().await?,
        None => None,
    };

    Ok(match detail {
        None => Some("The selected property cannot be linked."),
        Some(detail) if detail.linked_loan_account_id.is_some() => {
            Some("The selected property is already linked to a loan.")
        }
        Some(_) => None,
    })
}

/// Validates `field` when the account's type takes it, or else lets it through unwritten.
fn field_if<'a>(validator: &mut Validator<'a>, applies: bool, field: &'a str, rules: &[Rule<'_>]) {
    if applies {
        validator.field(field, rules);
    } else {
        validator.ignore(field);
    }
}

/// `detailFields()` over `ValidatesAccountDetailRules`: the fields of a property, a loan and a
/// credit card, each validated when the type takes it. With no type yet, all of them are.
fn detail_rules(
    validator: &mut Validator<'_>,
    input: &ApiInput,
    kind: Option<AccountType>,
    creating: bool,
    lookups: &Lookups,
    stored_card: Option<&CreditCardDetail>,
) {
    let real_estate = kind.is_none_or(|kind| kind == AccountType::RealEstate);
    let loan = kind.is_none_or(|kind| kind == AccountType::Loan);
    let card = kind.is_none_or(|kind| kind == AccountType::CreditCard);
    let since_1900 = input::on_or_after(date(1900, 1, 1), "1900-01-01");
    let until_today = input::on_or_before(laravel::now().date(), "today");
    let linked_loan = lookups.linked_loan();
    let due_on_due_date = |_: &Value| due_within_cycle(input, stored_card, "payment_due_date");
    let due_on_frequency = |_: &Value| due_within_cycle(input, stored_card, "statement_frequency");

    // An update changes only what it is sent, so the property type is demanded only on a new one.
    let property_type: &[Rule<'_>] = if creating && kind.is_some() {
        &[Rule::Required, Rule::String, Rule::OneOf(PROPERTY_TYPES)]
    } else {
        &[
            Rule::Sometimes,
            Rule::Required,
            Rule::String,
            Rule::OneOf(PROPERTY_TYPES),
        ]
    };
    field_if(validator, real_estate, "property_type", property_type);
    field_if(
        validator,
        real_estate,
        "address",
        &[Rule::Nullable, Rule::String, Rule::Max(500)],
    );
    field_if(
        validator,
        real_estate,
        "purchase_price",
        &[Rule::Nullable, Rule::Integer, Rule::Min(0)],
    );
    field_if(
        validator,
        real_estate,
        "purchase_date",
        &[
            Rule::Nullable,
            Rule::Check(&input::date),
            Rule::Check(&since_1900),
            Rule::Check(&until_today),
        ],
    );
    field_if(
        validator,
        real_estate,
        "area_value",
        &[
            Rule::Nullable,
            Rule::Numeric,
            Rule::Min(0),
            Rule::MaxNumber(99_999_999.99),
        ],
    );
    field_if(
        validator,
        real_estate,
        "area_unit",
        &[Rule::Nullable, Rule::String, Rule::OneOf(AREA_UNITS)],
    );
    field_if(
        validator,
        real_estate,
        "revaluation_percentage",
        &[Rule::Nullable, Rule::Numeric, Rule::Min(-100), Rule::Max(100)],
    );
    field_if(
        validator,
        real_estate,
        "notes",
        &[Rule::Nullable, Rule::String, Rule::Max(2000)],
    );
    field_if(
        validator,
        real_estate,
        "linked_loan_account_id",
        &[Rule::Nullable, Rule::String, Rule::Check(&linked_loan)],
    );
    field_if(
        validator,
        loan,
        "annual_interest_rate",
        &[Rule::Nullable, Rule::Numeric, Rule::Min(0), Rule::Max(100)],
    );
    field_if(
        validator,
        loan,
        "loan_term_months",
        &[Rule::Nullable, Rule::Integer, Rule::Min(1), Rule::Max(600)],
    );
    field_if(
        validator,
        loan,
        "original_amount",
        &[Rule::Nullable, Rule::Integer, Rule::Min(0)],
    );
    field_if(
        validator,
        loan,
        "loan_start_date",
        &[Rule::Nullable, Rule::Check(&input::date), Rule::Check(&since_1900)],
    );
    field_if(
        validator,
        card,
        "statement_closing_date",
        &[
            Rule::Nullable,
            Rule::RequiredWith(&["payment_due_date"]),
            Rule::Check(&input::date_format),
        ],
    );
    field_if(
        validator,
        card,
        "payment_due_date",
        &[
            Rule::Nullable,
            Rule::RequiredWith(&["statement_closing_date"]),
            Rule::Check(&input::date_format),
            Rule::Check(&due_on_due_date),
        ],
    );
    field_if(
        validator,
        card,
        "statement_frequency",
        &[
            Rule::Bail,
            Rule::Nullable,
            Rule::OneOf(STATEMENT_FREQUENCIES),
            Rule::Check(&due_on_frequency),
        ],
    );
    field_if(
        validator,
        card,
        "credit_limit",
        &[Rule::Nullable, Rule::Integer, Rule::Min(1), Rule::Max(MAX_CREDIT_LIMIT)],
    );
}

/// `App\Rules\PaymentDueAfterStatementClosing` over what the card ends up with: a statement is
/// charged on or after the day it closes, within the days its frequency allows. It sits on both
/// the due date and the frequency, and reports once, on the due date when sent.
fn due_within_cycle(input: &ApiInput, stored: Option<&CreditCardDetail>, attribute: &str) -> Option<String> {
    if attribute != "payment_due_date" && input.has("payment_due_date") {
        return None;
    }

    let sent_or_stored = |field: &str, stored_day: Option<Date>| match input.get(field) {
        Some(value) => value.as_str().and_then(overflowing_ymd),
        None => stored_day,
    };
    let closing_date = sent_or_stored(
        "statement_closing_date",
        stored.and_then(|detail| detail.statement_closing_date),
    )?;
    let due_date = sent_or_stored("payment_due_date", stored.and_then(|detail| detail.payment_due_date))?;
    if due_date < closing_date {
        return Some("The payment due date can't be before the statement closing date.".to_owned());
    }

    let frequency = input
        .get("statement_frequency")
        .and_then(Value::as_str)
        .and_then(enum_from::<StatementFrequency>)
        .or(stored.map(|detail| detail.statement_frequency))
        .unwrap_or_default();
    let max_days_to_pay = frequency.max_days_to_pay();

    (i64::from((due_date - closing_date).get_days()) > max_days_to_pay)
        .then(|| format!("The payment due date must be within {max_days_to_pay} days of the statement closing date."))
}

/// `syncOwnedFieldErrors()`: on a bank-connected account the currency, the bank and a type
/// without a ledger are the sync's. Only the first offending field is reported.
fn sync_owned_field_error(
    account: &Account,
    input: &ApiInput,
    requested: Option<AccountType>,
) -> Option<(&'static str, String)> {
    if !account.is_connected() {
        return None;
    }
    if input.has("currency_code") {
        return Some((
            "currency_code",
            "That account is connected to a bank, so its currency came from the bank and every synced transaction is denominated in it. Changing it would reinterpret the whole history.".to_owned(),
        ));
    }
    if input.has("bank_id") {
        return Some((
            "bank_id",
            "That account is connected to a bank, so its bank comes from the connection. To move it to another bank the user connects that bank in the Whisper Money app.".to_owned(),
        ));
    }

    let requested = requested.filter(|kind| !kind.can_sync_bank_transactions())?;
    Some((
        "type",
        format!(
            "That account is connected to a bank, so its type has to keep a transaction ledger: only checking, credit_card, savings and others do. A balance-only type like {} would leave the sync nowhere to write, and it would silently stop.",
            requested.as_str()
        ),
    ))
}

/// `realEstateAttributes()`: what is sent filled in of a property's fields.
fn real_estate_fields(input: &ApiInput) -> RealEstateDetailFields {
    RealEstateDetailFields {
        property_type: filled(input, "property_type", |value| value.as_str().and_then(enum_from)),
        address: some(filled(input, "address", text_value)),
        purchase_price: some(filled(input, "purchase_price", |value| Some(int_value(value)))),
        purchase_date: some(filled(input, "purchase_date", |value| value.as_str().and_then(php_day))),
        area_value: some(filled(input, "area_value", decimal)),
        area_unit: some(filled(input, "area_unit", text_value)),
        linked_loan_account_id: some(filled(input, "linked_loan_account_id", uuid)),
        notes: some(filled(input, "notes", text_value)),
        revaluation_percentage: some(filled(input, "revaluation_percentage", decimal)),
    }
}

/// `loanAttributes()`: what is sent filled in of a loan's terms, its start date as sent.
fn loan_fields(input: &ApiInput) -> LoanDetailFields {
    LoanDetailFields {
        annual_interest_rate: filled(input, "annual_interest_rate", decimal),
        loan_term_months: filled(input, "loan_term_months", |value| i32::try_from(int_value(value)).ok()),
        start_date: filled(input, "loan_start_date", |value| value.as_str().and_then(php_day)),
        original_amount: filled(input, "original_amount", |value| Some(int_value(value))),
    }
}

/// What is sent of a credit card's detail: a null clears a field, except the frequency.
fn credit_card_changes(input: &ApiInput) -> CreditCardChanges {
    let day = |value: &Value| value.as_str().and_then(strict_day);

    CreditCardChanges {
        statement_closing_date: sent(input, "statement_closing_date", day),
        payment_due_date: sent(input, "payment_due_date", day),
        credit_limit: sent(input, "credit_limit", |value| Some(int_value(value))),
        statement_frequency: filled(input, "statement_frequency", |value| value.as_str().and_then(enum_from))
            .present()
            .copied(),
    }
}

/// A field as sent, `null` included.
fn sent<T>(input: &ApiInput, field: &str, read: impl Fn(&Value) -> Option<T>) -> Sometimes<Option<T>> {
    match input.get(field) {
        None => Sometimes::Missing,
        Some(Value::Null) => Sometimes::Present(None),
        Some(value) => Sometimes::Present(read(value)),
    }
}

/// A field sent with a value: one left out or sent as `null` is left alone.
fn filled<T>(input: &ApiInput, field: &str, read: impl Fn(&Value) -> Option<T>) -> Sometimes<T> {
    input
        .get(field)
        .filter(|value| !value.is_null())
        .and_then(read)
        .map_or(Sometimes::Missing, Sometimes::Present)
}

fn some<T>(field: Sometimes<T>) -> Sometimes<Option<T>> {
    match field {
        Sometimes::Present(value) => Sometimes::Present(Some(value)),
        Sometimes::Missing => Sometimes::Missing,
    }
}

fn text(input: &ApiInput, field: &str) -> Option<String> {
    input.get(field).and_then(text_value)
}

fn text_value(value: &Value) -> Option<String> {
    value.as_str().map(str::to_owned)
}

fn uuid(value: &Value) -> Option<Uuid> {
    value.as_str().and_then(laravel_uuid)
}

/// A number the `numeric` rule let through, as the decimal column stores it.
fn decimal(value: &Value) -> Option<Decimal> {
    let text = php_string(value);
    let text = text.trim();

    text.parse().ok().or_else(|| {
        let number = text.parse::<f64>().ok()?;
        number.to_string().parse().ok()
    })
}
