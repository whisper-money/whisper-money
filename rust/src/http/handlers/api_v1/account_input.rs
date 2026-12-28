//! What `/api/v1/accounts` takes: `StoreAccountRequest`, `UpdateAccountRequest`, the
//! `AccountWriteRules` they share with the MCP tools and the settings form's
//! `ValidatesAccountDetailRules`, then the validated input as the account writer's changes.

use laravel::numeric::Decimal;
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::civil::Date;
use laravel::validation::{InvalidInput, Sometimes};
use serde_json::Value;

use super::input::{self, ApiInput, Rule, Validator, cast_to_string, int_value, overflowing_ymd};
use super::{enum_from, enum_values};
use crate::actions::account_details::SentDate;
use crate::actions::account_details::{
    CreditCardChanges, CycleRefusal, LoanDetailFields, MAX_CREDIT_LIMIT, RealEstateDetailFields,
};
use crate::actions::accounts::{AccountChanges, DetailChanges, NewAccount};
use crate::currencies;
use crate::enums::{AccountType, PropertyType, StatementFrequency};
use crate::locale::translate;
use crate::models::concerns::SoftDeletes;
use crate::models::{Account, Bank, CreditCardDetail, User};
use crate::rules::strict_day;
use crate::support::{date_parsing, mysql_date};

pub(crate) const AREA_UNITS: &[&str] = &["sqm", "sqft", "acres", "hectares"];
/// Fields that would point a new account at a bank connection.
const CONNECTION_FIELDS: [&str; 3] = ["banking_connection_id", "external_account_id", "is_connected"];
const SELECTION_INVALID: &str = "The selected :attribute is invalid.";
const MISSING_LOAN_FIELDS: &str = "This account has no loan details yet, so annual_interest_rate, loan_term_months and original_amount are all needed to create them. The loan details were left alone; any other field in the same call was saved.";

/// `StoreAccountRequest`: a new manual account, refused when it reaches for a bank connection or
/// gives a credit card a balance. Gives back the type, valid once this passes.
///
/// # Errors
///
/// Fails with the `422` of every field refused, or when the lookups can't be read.
pub async fn validate_store(user: &User, input: &ApiInput) -> laravel::Result<AccountType> {
    let kind = requested_type(input);
    let codes = currency_codes(user).await?;
    let lookups = Lookups::read(user, input).await?;
    let types = enum_values(&AccountType::ALL);
    let types: Vec<&str> = types.iter().map(String::as_str).collect();

    let mut validator = Validator::new(input);
    validator
        .field("name", &[Rule::Required, Rule::String])
        .field("type", &[Rule::Required, Rule::String, Rule::OneOf(&types)])
        .field("currency_code", &[Rule::Required, Rule::String, Rule::OneOf(&codes)])
        .field(
            "bank_id",
            &[Rule::Nullable, Rule::Exists(&exists_rule(lookups.bank_exists))],
        )
        .field("balance", &[Rule::Nullable, Rule::Integer]);
    linked_property_rule(&mut validator, kind, &lookups);
    detail_rules(&mut validator, input, kind, true, &lookups, None);

    let mut refusals = validator.unknown_field_refusals();
    refusals.extend(
        [connection_refusal(input), card_balance_refusal(input, kind)]
            .into_iter()
            .flatten()
            .map(|(field, message)| (field.to_owned(), message)),
    );
    validator.add_refusals(refusals).finish()?;

    kind.or_abort(422)
}

/// `UpdateAccountRequest`: an edit of `account`, whose detail is validated for the type it ends
/// up with. On a bank-connected account what the sync owns is refused.
///
/// # Errors
///
/// Fails with the `422` of every field refused, or when the lookups can't be read.
pub async fn validate_update(user: &User, account: &Account, input: &ApiInput) -> laravel::Result<()> {
    let requested = requested_type(input);
    let stored_card = account.credit_card_detail().first().await?;
    let codes = currency_codes(user).await?;
    let lookups = Lookups::read(user, input).await?;
    let types = enum_values(&AccountType::ALL);
    let types: Vec<&str> = types.iter().map(String::as_str).collect();

    let mut validator = Validator::new(input);
    validator
        .field("name", &[Rule::Sometimes, Rule::String])
        .field("type", &[Rule::Sometimes, Rule::String, Rule::OneOf(&types)])
        .field("currency_code", &[Rule::Sometimes, Rule::String, Rule::OneOf(&codes)])
        .field(
            "bank_id",
            &[Rule::Nullable, Rule::Exists(&exists_rule(lookups.bank_exists))],
        );
    ownership_rules(&mut validator);
    let kind = requested.unwrap_or(account.r#type);
    detail_rules(&mut validator, input, Some(kind), false, &lookups, stored_card.as_ref());

    let mut refusals = validator.unknown_field_refusals();
    if let Some((field, message)) = sync_owned_field_error(account, input, requested) {
        refusals.insert(field.to_owned(), message);
    }
    validator.add_refusals(refusals).finish()
}

/// The order both settings forms write their rules in.
const SETTINGS_FIELDS: [&str; 22] = [
    "name",
    "bank_id",
    "currency_code",
    "type",
    "balance",
    "invested_amount",
    "ownership_percentage",
    "ownership_applies_to_balance",
    "property_type",
    "address",
    "purchase_price",
    "purchase_date",
    "area_value",
    "area_unit",
    "linked_loan_account_id",
    "notes",
    "revaluation_percentage",
    "annual_interest_rate",
    "loan_term_months",
    "loan_start_date",
    "original_amount",
    "linked_real_estate_account_id",
];

/// The settings form's `StoreAccountRequest`: a card has a limit instead of a balance, and a new
/// loan takes its terms all together or not at all. Gives back the type, valid once this passes.
///
/// # Errors
///
/// Fails with the `422` of every field refused, or when the lookups can't be read.
// @parity form-request:App\Http\Requests\Settings\StoreAccountRequest
pub async fn validate_settings_store(user: &User, input: &ApiInput) -> laravel::Result<AccountType> {
    let kind = requested_type(input);
    let codes = currency_codes(user).await?;
    let lookups = Lookups::read(user, input).await?;
    let is = |wanted: AccountType| kind == Some(wanted);

    let mut validator = Validator::new(input);
    settings_rules(&mut validator, &codes);
    validator
        .field(
            "bank_id",
            &[Rule::Nullable, Rule::Exists(&exists_rule(lookups.bank_exists))],
        )
        .field_when(
            !is(AccountType::CreditCard),
            "balance",
            &[Rule::Nullable, Rule::Integer],
        )
        .field("invested_amount", &[Rule::Nullable, Rule::Integer]);
    real_estate_rules(&mut validator, is(AccountType::RealEstate), true, &lookups);
    loan_rules(&mut validator, is(AccountType::Loan), true);
    if is(AccountType::Loan) {
        linked_property_rule(&mut validator, kind, &lookups);
    }
    credit_limit_rule(&mut validator, is(AccountType::CreditCard));
    validator.in_order(&SETTINGS_FIELDS).finish()?;

    kind.or_abort(422)
}

/// The settings form's `UpdateAccountRequest`: a connected account keeps the bank and the currency
/// of its connection. What a loan without details still misses is told once the edit is written.
///
/// # Errors
///
/// Fails with the `422` of every field refused, or when the lookups can't be read.
// @parity form-request:App\Http\Requests\Settings\UpdateAccountRequest
pub async fn validate_settings_update(
    user: &User,
    account: &Account,
    input: &ApiInput,
) -> laravel::Result<AccountType> {
    let kind = requested_type(input);
    let lookups = Lookups::read(user, input).await?;
    let is = |wanted: AccountType| kind == Some(wanted);

    let mut validator = Validator::new(input);
    if account.is_connected() {
        let bank_id = account.bank_id.map(|id| id.to_string()).unwrap_or_default();
        settings_rules(&mut validator, &[account.currency_code.as_str()]);
        validator.field("bank_id", &[Rule::Required, Rule::OneOf(&[bank_id.as_str()])]);
    } else {
        let codes: Vec<&str> = currencies::account_codes().collect();
        settings_rules(&mut validator, &codes);
        validator.field(
            "bank_id",
            &[Rule::Nullable, Rule::Exists(&exists_rule(lookups.bank_exists))],
        );
    }
    ownership_rules(&mut validator);
    real_estate_rules(&mut validator, is(AccountType::RealEstate), true, &lookups);
    loan_rules(&mut validator, is(AccountType::Loan), false);
    validator.in_order(&SETTINGS_FIELDS).finish()?;

    kind.or_abort(422)
}

/// What both settings forms demand.
fn settings_rules(validator: &mut Validator<'_>, codes: &[&str]) {
    let types = enum_values(&AccountType::ALL);
    let types: Vec<&str> = types.iter().map(String::as_str).collect();

    validator
        .field("name", &[Rule::Required, Rule::String])
        .field("currency_code", &[Rule::Required, Rule::String, Rule::OneOf(codes)])
        .field("type", &[Rule::Required, Rule::String, Rule::OneOf(&types)]);
}

/// What `CreateAccount` (the MCP tool) asks of the same input as [`validate_store`], one stage at a
/// time: each of them answers alone. Gives back the type.
///
/// # Errors
///
/// As [`validate_store`].
pub(crate) async fn validate_tool_create(user: &User, input: &ApiInput) -> laravel::Result<AccountType> {
    refuse(connection_refusal(input))?;
    type_rule(input, true)?;
    let kind = requested_type(input).or_abort(422)?;
    refuse(card_balance_refusal(input, Some(kind)))?;

    let codes = currency_codes(user).await?;
    let lookups = Lookups::read(user, input).await?;
    let mut validator = Validator::new(input);
    validator
        .field("name", &[Rule::Required, Rule::String])
        .field(
            "bank_id",
            &[Rule::Nullable, Rule::Exists(&exists_rule(lookups.bank_exists))],
        )
        .field("currency_code", &[Rule::Required, Rule::String, Rule::OneOf(&codes)])
        .field("balance", &[Rule::Nullable, Rule::Integer]);
    detail_rules(&mut validator, input, Some(kind), true, &lookups, None);
    linked_property_rule(&mut validator, Some(kind), &lookups);
    validator.finish()?;
    refuse_empty_text(input, &["bank_id", "balance"])?;
    refuse_empty_details(input, kind, false)?;

    Ok(kind)
}

/// What `UpdateAccount` (the MCP tool) asks of the same input as [`validate_update`], one stage at
/// a time. [`refuse_empty_details`] is left to the caller: PHP trips on those with the account
/// already saved.
///
/// # Errors
///
/// As [`validate_update`].
pub(crate) async fn validate_tool_update(user: &User, account: &Account, input: &ApiInput) -> laravel::Result<()> {
    type_rule(input, false)?;
    let requested = requested_type(input);
    refuse(sync_owned_field_error(account, input, requested))?;

    let stored_card = account.credit_card_detail().first().await?;
    let codes = currency_codes(user).await?;
    let lookups = Lookups::read(user, input).await?;
    let kind = requested.unwrap_or(account.r#type);
    let mut validator = Validator::new(input);
    validator
        .field("name", &[Rule::Sometimes, Rule::String])
        .field(
            "bank_id",
            &[Rule::Nullable, Rule::Exists(&exists_rule(lookups.bank_exists))],
        )
        .field("currency_code", &[Rule::Sometimes, Rule::String, Rule::OneOf(&codes)]);
    ownership_rules(&mut validator);
    detail_rules(&mut validator, input, Some(kind), false, &lookups, stored_card.as_ref());
    validator.finish()?;

    refuse_empty_text(
        input,
        &["bank_id", "ownership_percentage", "ownership_applies_to_balance"],
    )
}

/// Empty text passes the rules of an optional field, and no number, date or id column takes it: the
/// write fails, as PHP's does. The API never sees one, its middleware reads it as null.
fn refuse_empty_text(input: &ApiInput, fields: &[&str]) -> laravel::Result<()> {
    let empty = |field: &&&str| input.text(field).is_some_and(|text| text.trim().is_empty());

    match fields.iter().find(empty) {
        Some(field) => Err(laravel::Error::msg(format!("Empty text is no `{field}`."))),
        None => Ok(()),
    }
}

/// [`refuse_empty_text`] of the details written for an account of this kind. A loan's aren't when it
/// has none yet (`has_loan`) and a term is missing.
///
/// # Errors
///
/// Fails when a detail that would be written is empty text.
pub(crate) fn refuse_empty_details(input: &ApiInput, kind: AccountType, has_loan: bool) -> laravel::Result<()> {
    const LOAN_TERMS: &[&str] = &["annual_interest_rate", "loan_term_months", "original_amount"];
    let sent = |field: &&str| input.get(field).is_some_and(|value| !value.is_null());
    let fields: &[&str] = match kind {
        AccountType::RealEstate => &[
            "purchase_price",
            "purchase_date",
            "area_value",
            "revaluation_percentage",
            "linked_loan_account_id",
        ],
        AccountType::Loan if has_loan || LOAN_TERMS.iter().all(sent) => LOAN_TERMS,
        AccountType::CreditCard => &[
            "statement_closing_date",
            "payment_due_date",
            "statement_frequency",
            "credit_limit",
        ],
        _ => &[],
    };

    refuse_empty_text(input, fields)
}

/// `typeRule()`.
fn type_rule(input: &ApiInput, required: bool) -> laravel::Result<()> {
    let types = enum_values(&AccountType::ALL);
    let types: Vec<&str> = types.iter().map(String::as_str).collect();
    let presence = if required { Rule::Required } else { Rule::Sometimes };

    Validator::new(input)
        .field("type", &[presence, Rule::String, Rule::OneOf(&types)])
        .finish()
}

fn ownership_rules(validator: &mut Validator<'_>) {
    validator
        .field(
            "ownership_percentage",
            &[Rule::Sometimes, Rule::Integer, Rule::Min(1), Rule::Max(100)],
        )
        .field("ownership_applies_to_balance", &[Rule::Sometimes, Rule::Boolean]);
}

/// `linkedRealEstateAccountRules()`: the property a new loan is the mortgage of.
fn linked_property_rule(validator: &mut Validator<'_>, kind: Option<AccountType>, lookups: &Lookups) {
    let exists = exists_rule(lookups.property_exists);
    let linkable = |_: &Value| lookups.property_refusal.map(translate);

    validator.field_when(
        kind.is_none_or(|kind| kind == AccountType::Loan),
        "linked_real_estate_account_id",
        &[
            Rule::Nullable,
            Rule::String,
            Rule::Exists(&exists),
            Rule::Check(&linkable),
        ],
    );
}

/// A field refused, and why.
type Refusal = (&'static str, String);

/// `throwIfAny()`.
fn refuse(refusal: Option<Refusal>) -> laravel::Result<()> {
    let Some((field, message)) = refusal else {
        return Ok(());
    };
    let mut invalid = InvalidInput::new();
    invalid.add(field, message);

    Err(invalid.into())
}

/// `connectionFieldErrors()`: only the first field is reported.
fn connection_refusal(input: &ApiInput) -> Option<Refusal> {
    let field = CONNECTION_FIELDS.into_iter().find(|field| input.has(field))?;

    Some((
        field,
        "A bank-connected account cannot be created from here: it is born from the bank's consent flow, which only the user can go through in the Whisper Money app. Create a manual account instead, or ask the user to connect the bank themselves.".to_owned(),
    ))
}

/// `creditCardBalanceErrors()`.
fn card_balance_refusal(input: &ApiInput, kind: Option<AccountType>) -> Option<Refusal> {
    (input.has("balance") && kind.is_some_and(|kind| !kind.has_balance())).then(|| {
        (
            "balance",
            "A credit card has no balance: leave balance out and send credit_limit instead. What is in use of the card is worked out from its transactions.".to_owned(),
        )
    })
}

/// `requestedType()`: the type sent, when it is one.
#[must_use]
pub fn requested_type(input: &ApiInput) -> Option<AccountType> {
    input.get("type").and_then(Value::as_str).and_then(enum_from)
}

/// A new account of `kind` from the validated input, in the space or in its owner's current one.
///
/// # Errors
///
/// Fails, as PHP's insert does, on a date the database can't store.
pub fn new_account(input: &ApiInput, kind: AccountType, space_id: Option<Uuid>) -> laravel::Result<NewAccount> {
    let bank_id = sent_bank(input)?.present().copied().flatten();
    let real_estate = (kind == AccountType::RealEstate).then(|| real_estate_fields(input));
    if real_estate
        .as_ref()
        .is_some_and(|(_, purchase)| purchase.as_ref().is_some_and(|sent| !sent.storable))
    {
        laravel::abort!(500);
    }
    let real_estate = real_estate.map(|(fields, _)| fields);
    let loan = (kind == AccountType::Loan).then(|| loan_fields(input));
    if loan
        .as_ref()
        .is_some_and(|loan| loan.start_refused && loan.fields.missing_for_creation(false).is_empty())
    {
        laravel::abort!(500);
    }
    let loan = loan.map(|loan| loan.fields);

    Ok(NewAccount {
        name: input.get("name").and_then(input::text_value).unwrap_or_default(),
        bank_id,
        currency_code: input
            .get("currency_code")
            .and_then(input::text_value)
            .unwrap_or_default(),
        r#type: kind,
        balance: input
            .filled("balance", |value| Some(int_value(value)))
            .present()
            .copied(),
        invested_amount: None,
        space_id,
        credit_card: credit_card_changes(input),
        purchase_drawn_from: real_estate
            .as_ref()
            .and(input.get("purchase_date"))
            .and_then(input::carbon_moment),
        real_estate,
        loan,
        linked_real_estate_account_id: input.get("linked_real_estate_account_id").and_then(input::uuid_value),
    })
}

/// The bank sent. An empty list passes `exists`, and PHP then fails to write it.
fn sent_bank(input: &ApiInput) -> laravel::Result<Sometimes<Option<Uuid>>> {
    if input.get("bank_id").is_some_and(Value::is_array) {
        laravel::abort!(500);
    }

    Ok(input.sent("bank_id", input::uuid_value))
}

/// What the validated input changes of the account's own columns.
///
/// # Errors
///
/// Fails, as PHP's update does, on a list for a bank.
pub fn account_changes(input: &ApiInput) -> laravel::Result<AccountChanges> {
    Ok(AccountChanges {
        name: input.filled("name", input::text_value),
        bank_id: sent_bank(input)?,
        currency_code: input.filled("currency_code", input::text_value),
        r#type: requested_type(input).map_or(Sometimes::Missing, Sometimes::Present),
        ownership_percentage: input.filled("ownership_percentage", |value| i8::try_from(int_value(value)).ok()),
        ownership_applies_to_balance: input.filled("ownership_applies_to_balance", |value| {
            Some(matches!(value, Value::Bool(true)) || cast_to_string(value) == "1")
        }),
    })
}

/// What the validated input changes of the detail of `kind`, the type the account ends up with.
#[must_use]
pub fn detail_changes(input: &ApiInput, kind: AccountType) -> DetailChanges {
    match kind {
        AccountType::RealEstate => {
            let (fields, purchase) = real_estate_fields(input);
            DetailChanges::RealEstate(fields, purchase)
        }
        AccountType::Loan => {
            let LoanInput { fields, start_refused } = loan_fields(input);
            let start = sent_date(input, "loan_start_date", !start_refused).filter(|_| !fields.start_date.is_missing());
            DetailChanges::Loan(fields, start)
        }
        AccountType::CreditCard => DetailChanges::CreditCard(credit_card_changes(input)),
        _ => DetailChanges::None,
    }
}

/// How Eloquent reads a sent date (`fromDateTime()`), which decides whether an edit writes it. One it
/// can't read is no stored day's reading, and can't be stored.
fn sent_date(input: &ApiInput, field: &str, storable: bool) -> Option<SentDate> {
    let value = input.get(field).filter(|value| !value.is_null())?;
    let moment = date_parsing::eloquent_date(&cast_to_string(value), laravel::now().timestamp());

    Some(SentDate {
        storable: storable && moment.is_some(),
        read_as: moment.map(|moment| moment.date_time_string()).unwrap_or_default(),
    })
}

/// `missingLoanFieldErrors()`: the loan terms an edit left a loan without, worded for the caller.
#[must_use]
pub fn missing_loan_fields(missing: Vec<&'static str>) -> InvalidInput {
    let mut invalid = InvalidInput::new();
    for field in missing {
        invalid.add(field, MISSING_LOAN_FIELDS);
    }

    invalid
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

/// What the rules look up in the database, read before the fields are checked: `exists` reads the
/// table as it is, soft-deleted rows included, where the linked property's own check doesn't.
struct Lookups {
    bank_exists: bool,
    loan_exists: bool,
    property_exists: bool,
    /// `linkedRealEstateAccountRules()`'s closure: why the property named can't be linked.
    property_refusal: Option<&'static str>,
}

impl Lookups {
    async fn read(user: &User, input: &ApiInput) -> laravel::Result<Self> {
        let bank_exists = match input.get("bank_id").and_then(input::uuid_value) {
            Some(id) => Bank::query().filter(Bank::id.eq(id)).exists().await?,
            None => false,
        };
        let owns = async |field: &str, kind: AccountType| -> laravel::Result<bool> {
            let Some(id) = input.get(field).and_then(input::uuid_value) else {
                return Ok(false);
            };
            Account::query()
                .filter(Account::id.eq(id) & Account::user_id.eq(user.id) & Account::r#type.eq(kind))
                .exists()
                .await
        };

        Ok(Self {
            bank_exists,
            loan_exists: owns("linked_loan_account_id", AccountType::Loan).await?,
            property_exists: owns("linked_real_estate_account_id", AccountType::RealEstate).await?,
            property_refusal: property_refusal(user, input).await?,
        })
    }
}

/// `exists` with its lookup already made. An empty list passes it, as none of its ids is missing.
fn exists_rule(exists: bool) -> impl Fn(&Value) -> Option<String> {
    move |value| {
        let empty_list = value.as_array().is_some_and(Vec::is_empty);
        (!exists && !empty_list).then(|| SELECTION_INVALID.to_owned())
    }
}

/// Why the property a new loan names can't be linked to it: it isn't one of the user's live
/// properties with a detail, or another loan has it already.
async fn property_refusal(user: &User, input: &ApiInput) -> laravel::Result<Option<&'static str>> {
    let Some(sent) = input
        .get("linked_real_estate_account_id")
        .filter(|value| value.is_string())
    else {
        return Ok(None);
    };
    let property = match input::uuid_value(sent) {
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

/// `detailFields()`: the fields of a property, a loan and a credit card, each validated when the
/// type takes it, and let through unwritten when it doesn't. With no type yet, all of them are.
fn detail_rules(
    validator: &mut Validator<'_>,
    input: &ApiInput,
    kind: Option<AccountType>,
    creating: bool,
    lookups: &Lookups,
    stored_card: Option<&CreditCardDetail>,
) {
    let takes = |taker: AccountType| kind.is_none_or(|kind| kind == taker);
    // An edit changes only what it is sent, so the property type is demanded only on a new one.
    let property_type_demanded = creating && kind.is_some();
    real_estate_rules(
        validator,
        takes(AccountType::RealEstate),
        property_type_demanded,
        lookups,
    );
    loan_rules(validator, takes(AccountType::Loan), false);
    card_rules(validator, takes(AccountType::CreditCard), input, stored_card);
}

/// `realEstateDetailRules()`.
fn real_estate_rules(validator: &mut Validator<'_>, applies: bool, property_type_demanded: bool, lookups: &Lookups) {
    let property_types = enum_values(&PropertyType::ALL);
    let property_types: Vec<&str> = property_types.iter().map(String::as_str).collect();
    let since_1900 = input::on_or_after("1900-01-01");
    let until_today = input::on_or_before("today");
    let linked_loan = exists_rule(lookups.loan_exists);
    let property_type = [Rule::Required, Rule::String, Rule::OneOf(&property_types)];
    let property_type_if_sent = [
        Rule::Sometimes,
        Rule::Required,
        Rule::String,
        Rule::OneOf(&property_types),
    ];

    validator
        .field_when(
            applies,
            "property_type",
            if property_type_demanded {
                &property_type
            } else {
                &property_type_if_sent
            },
        )
        .field_when(applies, "address", &[Rule::Nullable, Rule::String, Rule::Max(500)])
        .field_when(
            applies,
            "purchase_price",
            &[Rule::Nullable, Rule::Integer, Rule::Min(0)],
        )
        .field_when(
            applies,
            "purchase_date",
            &[
                Rule::Nullable,
                Rule::Check(&input::date),
                Rule::Check(&since_1900),
                Rule::Check(&until_today),
            ],
        )
        .field_when(
            applies,
            "area_value",
            &[
                Rule::Nullable,
                Rule::Numeric,
                Rule::Min(0),
                Rule::MaxNumber(99_999_999.99),
            ],
        )
        .field_when(
            applies,
            "area_unit",
            &[Rule::Nullable, Rule::String, Rule::OneOf(AREA_UNITS)],
        )
        .field_when(
            applies,
            "revaluation_percentage",
            &[Rule::Nullable, Rule::Numeric, Rule::Min(-100), Rule::Max(100)],
        )
        .field_when(applies, "notes", &[Rule::Nullable, Rule::String, Rule::Max(2000)])
        .field_when(
            applies,
            "linked_loan_account_id",
            &[Rule::Nullable, Rule::String, Rule::Exists(&linked_loan)],
        );
}

/// `loanDetailRules()`. Only the settings form asks for a new loan's `complete_set`: elsewhere its
/// terms are demanded together once its detail is created.
fn loan_rules(validator: &mut Validator<'_>, applies: bool, complete_set: bool) {
    let with = |others: &'static [&'static str]| Rule::RequiredWith(if complete_set { others } else { &[] });
    let since_1900 = input::on_or_after("1900-01-01");

    validator
        .field_when(
            applies,
            "annual_interest_rate",
            &[
                Rule::Nullable,
                with(&["loan_term_months", "original_amount", "loan_start_date"]),
                Rule::Numeric,
                Rule::Min(0),
                Rule::Max(100),
            ],
        )
        .field_when(
            applies,
            "loan_term_months",
            &[
                Rule::Nullable,
                with(&["annual_interest_rate", "original_amount", "loan_start_date"]),
                Rule::Integer,
                Rule::Min(1),
                Rule::Max(600),
            ],
        )
        .field_when(
            applies,
            "original_amount",
            &[
                Rule::Nullable,
                with(&["annual_interest_rate", "loan_term_months", "loan_start_date"]),
                Rule::Integer,
                Rule::Min(0),
            ],
        )
        .field_when(
            applies,
            "loan_start_date",
            &[Rule::Nullable, Rule::Check(&input::date), Rule::Check(&since_1900)],
        );
}

/// `creditCardDetailRules()`: the statement dates go together, and the cycle they make is checked
/// against what the card already has.
fn card_rules(validator: &mut Validator<'_>, applies: bool, input: &ApiInput, stored: Option<&CreditCardDetail>) {
    let frequencies = enum_values(&StatementFrequency::ALL);
    let frequencies: Vec<&str> = frequencies.iter().map(String::as_str).collect();
    let cycle_on_due_date = |_: &Value| statement_cycle_refusal(input, stored, "payment_due_date");
    let cycle_on_frequency = |_: &Value| statement_cycle_refusal(input, stored, "statement_frequency");

    validator
        .field_when(
            applies,
            "statement_closing_date",
            &[
                Rule::Nullable,
                Rule::RequiredWith(&["payment_due_date"]),
                Rule::Check(&input::date_format),
            ],
        )
        .field_when(
            applies,
            "payment_due_date",
            &[
                Rule::Nullable,
                Rule::RequiredWith(&["statement_closing_date"]),
                Rule::Check(&input::date_format),
                Rule::Check(&cycle_on_due_date),
            ],
        )
        .field_when(
            applies,
            "statement_frequency",
            &[
                Rule::Bail,
                Rule::Nullable,
                Rule::OneOf(&frequencies),
                Rule::Check(&cycle_on_frequency),
            ],
        );
    credit_limit_rule(validator, applies);
}

/// `creditLimitRules()`.
fn credit_limit_rule(validator: &mut Validator<'_>, applies: bool) {
    validator.field_when(
        applies,
        "credit_limit",
        &[Rule::Nullable, Rule::Integer, Rule::Min(1), Rule::Max(MAX_CREDIT_LIMIT)],
    );
}

/// `PaymentDueAfterStatementClosing` over what the card ends up with: a field left out keeps its
/// stored value, a sent one is read as `createFromFormat('!Y-m-d')` reads it. It sits on both the
/// due date and the frequency, and reports once, on the due date when sent.
fn statement_cycle_refusal(input: &ApiInput, stored: Option<&CreditCardDetail>, attribute: &str) -> Option<String> {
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
    let frequency = input
        .get("statement_frequency")
        .and_then(Value::as_str)
        .and_then(enum_from::<StatementFrequency>)
        .or(stored.map(|detail| detail.statement_frequency))
        .unwrap_or_default();

    CycleRefusal::of(closing_date, due_date, frequency).map(|refusal| match refusal {
        CycleRefusal::DueBeforeClosing => CycleRefusal::DUE_BEFORE_CLOSING.to_owned(),
        CycleRefusal::DueTooLate { max_days_to_pay } => {
            CycleRefusal::DUE_TOO_LATE.replace(":days", &max_days_to_pay.to_string())
        }
    })
}

/// `syncOwnedFieldErrors()`: on a bank-connected account the currency, the bank and a type
/// without a ledger are the sync's. Only the first offending field is reported.
fn sync_owned_field_error(account: &Account, input: &ApiInput, requested: Option<AccountType>) -> Option<Refusal> {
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

/// `realEstateAttributes()`: what is sent filled in of a property's fields, with the purchase date
/// as sent. Its `date:Y-m-d` cast hands that date to MySQL as sent, which reads it into the row or
/// refuses it, failing the write: a refused one stands in as any day.
fn real_estate_fields(input: &ApiInput) -> (RealEstateDetailFields, Option<SentDate>) {
    let stored = input
        .get("purchase_date")
        .filter(|value| !value.is_null())
        .map(|value| mysql_date::stored(&cast_to_string(value)));
    let purchase_date = match stored {
        Some(day) => Sometimes::Present(Some(day.unwrap_or(laravel::time::civil::date(1970, 1, 1)))),
        None => Sometimes::Missing,
    };
    let purchase = sent_date(input, "purchase_date", stored.flatten().is_some());

    let fields = RealEstateDetailFields {
        property_type: input.filled("property_type", |value| value.as_str().and_then(enum_from)),
        address: input.filled_as_some("address", input::text_value),
        purchase_price: input.filled_as_some("purchase_price", |value| Some(int_value(value))),
        purchase_date,
        area_value: input.filled_as_some("area_value", decimal_value),
        area_unit: input.filled_as_some("area_unit", input::text_value),
        linked_loan_account_id: input.filled_as_some("linked_loan_account_id", input::uuid_value),
        notes: input.filled_as_some("notes", input::text_value),
        revaluation_percentage: input.filled_as_some("revaluation_percentage", decimal_value),
    };

    (fields, purchase)
}

/// `loanAttributes()`: what is sent filled in of a loan's terms. Its `date` cast reads the start
/// date as Eloquent does (a number is a Unix timestamp) and stores that moment's day.
fn loan_fields(input: &ApiInput) -> LoanInput {
    let mut start_refused = false;
    // PHP reads an empty date (`if ($loanStartDate)`) as none sent.
    let start_date = match input
        .get("loan_start_date")
        .filter(|value| !value.is_null() && *value != "")
    {
        Some(value) => {
            let stored = date_parsing::eloquent_date(&cast_to_string(value), laravel::now().timestamp())
                .and_then(|moment| mysql_date::stored(&moment.date_time_string()));
            start_refused = stored.is_none();
            // A refused date is still a date sent: the write it fails is rolled back, so any day
            // stands in for it.
            Sometimes::Present(stored.unwrap_or(laravel::time::civil::date(1970, 1, 1)))
        }
        None => Sometimes::Missing,
    };

    LoanInput {
        fields: LoanDetailFields {
            annual_interest_rate: input.filled("annual_interest_rate", decimal_value),
            loan_term_months: input.filled("loan_term_months", |value| i32::try_from(int_value(value)).ok()),
            start_date,
            original_amount: input.filled("original_amount", |value| Some(int_value(value))),
        },
        start_refused,
    }
}

/// A loan's terms as sent, and whether its start date is one the write fails on (Eloquent can't
/// read it or MySQL refuses it). PHP fails only once it writes the detail, so a request that
/// writes none is answered as if it were fine.
struct LoanInput {
    fields: LoanDetailFields,
    start_refused: bool,
}

/// What is sent of a credit card's detail: a null clears a field, except the frequency.
fn credit_card_changes(input: &ApiInput) -> CreditCardChanges {
    let day = |value: &Value| value.as_str().and_then(strict_day);

    CreditCardChanges {
        statement_closing_date: input.sent("statement_closing_date", day),
        payment_due_date: input.sent("payment_due_date", day),
        credit_limit: input.sent("credit_limit", |value| Some(int_value(value))),
        statement_frequency: input
            .filled("statement_frequency", |value| value.as_str().and_then(enum_from))
            .present()
            .copied(),
    }
}

/// A number the `numeric` rule let through, as the decimal column stores it.
fn decimal_value(value: &Value) -> Option<Decimal> {
    let text = cast_to_string(value);
    let text = text.trim();

    text.parse().ok().or_else(|| {
        let number = text.parse::<f64>().ok()?;
        number.to_string().parse().ok()
    })
}
