//! `App\Http\Controllers\Settings\AccountController`: creating, editing and deleting an account
//! from the accounts page. The old "Manage accounts" page it replaced is a redirect now.

use laravel::db;
use laravel::model::update;
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::validation::{Rule, Rules, Sometimes, ValidRequest, ValidatesRequest, invalid};

use laravel::numeric::Decimal;
use laravel::time::civil::Date;
use laravel::validation::{Field, RuleError, ValidationRule};

use crate::actions::account_details::{CreditCardChanges, LoanDetailFields, RealEstateDetailFields};
use crate::actions::accounts::{self, AccountChanges, DetailChanges, NewAccount};
use crate::currencies;
use crate::enums::AccountType;
use crate::http::handlers::translate;
use crate::http::redirects::{back, previous_path};
use crate::models::concerns::SoftDeletes;
use crate::models::{Account, AccountPolicy, Bank, RealEstateDetail, Transaction, User};
use crate::rules::NotBefore1900;

/// Far above any real card, low enough to stay clear of the column's range.
const MAX_CREDIT_LIMIT: i64 = 1_000_000_000_000_000;

/// `StoreAccountRequest`. A real estate or loan account's own fields are validated apart, once
/// these pass: [`RealEstateDetailFields`] and [`LoanSettingsFields`].
///
/// Partial: so their errors come only after the account's own, where PHP reports all of them at
/// once.
// @parity form-request:App\Http\Requests\Settings\StoreAccountRequest partial
#[laravel::input]
pub struct StoreAccount {
    #[validate(required)]
    name: String,
    #[validate(exists(Bank::id), invalid = "The selected bank id is invalid.")]
    bank_id: Option<Uuid>,
    #[validate(required)]
    currency_code: String,
    #[validate(required, invalid = "The selected type is invalid.")]
    r#type: AccountType,
    #[validate(invalid = "The balance field must be an integer.")]
    balance: Option<i64>,
    #[validate(invalid = "The invested amount field must be an integer.")]
    invested_amount: Option<i64>,
    #[validate(invalid = "The credit limit field must be an integer.")]
    credit_limit: Sometimes<Option<i64>>,
}

impl ValidatesRequest for StoreAccount {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        request.authenticated().await
    }

    /// A first account sets the user's own currency, so it is limited to the ones a user may
    /// keep their totals in. A card has a limit instead of a balance.
    async fn rules(&self, request: &Request, rules: Rules) -> laravel::Result<Rules> {
        let user: User = request.user().await?.or_abort(401)?;
        let has_accounts = Account::query()
            .filter(Account::user_id.eq(user.id) & Account::not_deleted())
            .exists()
            .await?;
        let codes: Vec<_> = if has_accounts {
            currencies::account_codes().collect()
        } else {
            currencies::primary_codes().collect()
        };

        let rules = rules.field("currency_code", [Rule::one_of(codes)]);
        if self.r#type.has_balance() {
            return Ok(rules);
        }

        Ok(rules.field("credit_limit", [Rule::min_value(1), Rule::max_value(MAX_CREDIT_LIMIT)]))
    }
}

/// `UpdateAccountRequest`. A connected account keeps the bank and currency of its connection. A
/// real estate or loan account's own fields are validated apart, as for [`StoreAccount`].
///
/// Partial: as for [`StoreAccount`], their errors come only after the account's own.
// @parity form-request:App\Http\Requests\Settings\UpdateAccountRequest partial
#[laravel::input]
pub struct UpdateAccount {
    #[validate(required)]
    name: String,
    #[validate(invalid = "The selected bank id is invalid.")]
    bank_id: Sometimes<Option<Uuid>>,
    #[validate(required)]
    currency_code: String,
    #[validate(required, invalid = "The selected type is invalid.")]
    r#type: AccountType,
    #[validate(
        min_value(1),
        max_value(100),
        invalid = "The ownership percentage field must be an integer."
    )]
    ownership_percentage: Sometimes<i64>,
    #[validate(invalid = "The ownership applies to balance field must be true or false.")]
    ownership_applies_to_balance: Sometimes<bool>,
}

impl ValidatesRequest for UpdateAccount {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        request.authenticated().await
    }

    async fn rules(&self, request: &Request, rules: Rules) -> laravel::Result<Rules> {
        let account: Account = request.model("account").await?;
        if !account.is_connected() {
            return Ok(rules
                .field("bank_id", [Rule::exists(Bank::id)])
                .field("currency_code", [Rule::one_of(currencies::account_codes())]));
        }

        let bank_id = account.bank_id.map(|bank_id| bank_id.to_string()).unwrap_or_default();

        Ok(rules
            .field("bank_id", [Rule::required(), Rule::one_of([bank_id])])
            .field("currency_code", [Rule::one_of([account.currency_code])]))
    }
}

// @parity route:GET /settings/accounts
pub async fn index() -> Redirect {
    Redirect::to(laravel::url::to("/accounts")).permanent()
}

/// Creates the account and sends the user back to the page they were on, or answers a JSON
/// request (the onboarding form) with the account.
// @parity route:POST /settings/accounts partial
// Partial: the JSON answer leaves out PHP's `user` and `credit_card_detail` relations.
pub async fn store(
    Authenticated(user): Authenticated<User>,
    input: ValidRequest<StoreAccount>,
) -> laravel::Result<Response> {
    let (form, request) = input.into_parts();
    let (real_estate, loan) = match form.r#type {
        AccountType::RealEstate => (Some(real_estate_fields(&request).await?), None),
        AccountType::Loan => (None, Some(request.validate::<LoanSettingsFields>().await?)),
        _ => (None, None),
    };
    let linked_real_estate_account_id = loan.as_ref().and_then(|loan| loan.linked_real_estate_account_id);
    let account = accounts::create(
        &user,
        NewAccount {
            name: form.name,
            bank_id: form.bank_id,
            currency_code: form.currency_code,
            r#type: form.r#type,
            balance: form.balance,
            invested_amount: form.invested_amount,
            space_id: None,
            credit_card: CreditCardChanges {
                credit_limit: form.credit_limit,
                ..CreditCardChanges::default()
            },
            real_estate,
            loan: loan.map(LoanSettingsFields::into_detail),
            linked_real_estate_account_id,
        },
    )
    .await?;

    if request.wants_json() {
        return Ok((StatusCode::CREATED, Json(account)).into_response());
    }

    Ok(Redirect::to(laravel::url::to(&previous_path(&request))).into_response())
}

// @parity route:PATCH /settings/accounts/{account} partial
// Partial: see `crate::actions::accounts::update` for what editing an account doesn't do yet.
pub async fn update(
    Authenticated(user): Authenticated<User>,
    mut account: Account,
    input: ValidRequest<UpdateAccount>,
) -> laravel::Result<Redirect> {
    let (form, request) = input.into_parts();
    user.authorize(AccountPolicy::update, &account).await?;
    // The request's rules skip a field it leaves out, so a connected account's bank is required here...
    if account.is_connected() && form.bank_id.is_missing() {
        invalid!(bank_id => "The bank id field is required.");
    }

    let details = match form.r#type {
        AccountType::RealEstate => DetailChanges::RealEstate(real_estate_fields(&request).await?),
        AccountType::Loan => DetailChanges::Loan(request.validate::<LoanSettingsFields>().await?.into_detail()),
        _ => DetailChanges::None,
    };
    let changes = AccountChanges {
        name: Sometimes::Present(form.name),
        bank_id: form.bank_id,
        currency_code: Sometimes::Present(form.currency_code),
        r#type: Sometimes::Present(form.r#type),
        ownership_percentage: match form.ownership_percentage {
            // Validated as 1 to 100.
            Sometimes::Present(percentage) => Sometimes::Present(i8::try_from(percentage).ok().or_abort(422)?),
            Sometimes::Missing => Sometimes::Missing,
        },
        ownership_applies_to_balance: form.ownership_applies_to_balance,
    };
    let missing_loan_fields = accounts::update(&mut account, changes, details).await?;
    if !missing_loan_fields.is_empty() {
        return Ok(back(&request).with_errors(crate::http::handlers::required_errors(&missing_loan_fields)));
    }

    Ok(back(&request))
}

/// Deletes the account and its transactions. A connected account has to be archived first:
/// archiving detaches it from the bank, which deleting doesn't do.
// @parity route:DELETE /settings/accounts/{account}
pub async fn destroy(Authenticated(user): Authenticated<User>, mut account: Account) -> laravel::Result<Redirect> {
    user.authorize(AccountPolicy::delete, &account).await?;

    if account.is_connected() {
        laravel::abort!(
            403,
            "{}",
            translate("Archive this account first: it is still connected to your bank.")
        );
    }

    let now = laravel::now().timestamp();
    db::transaction(async |_| {
        Transaction::query()
            .filter(Transaction::account_id.eq(account.id) & Transaction::not_deleted())
            .update()
            .deleted_at(now)
            .await?;
        update!(account { deleted_at: now }).await
    })
    .await?;

    Ok(Redirect::to(laravel::url::to("/accounts")))
}

/// A real estate account's fields on a settings form, where the property type is required and a
/// field sent empty is left alone.
async fn real_estate_fields(request: &Request) -> laravel::Result<RealEstateDetailFields> {
    let fields = request.validate::<RealEstateDetailFields>().await?;
    if fields.property_type.is_missing() {
        invalid!(property_type => "The property type field is required.");
    }

    Ok(fields.without_nulls())
}

/// A loan account's fields on a settings form (`loanDetailRules()`, and on a new loan
/// `linkedRealEstateAccountRules()`): a new loan takes its terms all together or not at all, and
/// may be the mortgage of one of the user's properties not paid by another loan yet.
#[laravel::input]
pub struct LoanSettingsFields {
    #[validate(
        min_value(0),
        max_value(100),
        invalid = "The annual interest rate field must be a number."
    )]
    annual_interest_rate: Option<Decimal>,
    #[validate(
        min_value(1),
        max_value(600),
        invalid = "The loan term months field must be an integer."
    )]
    loan_term_months: Option<i32>,
    #[validate(NotBefore1900, invalid = "The loan start date field must be a valid date.")]
    loan_start_date: Option<Date>,
    #[validate(min_value(0), invalid = "The original amount field must be an integer.")]
    original_amount: Option<i64>,
    #[validate(invalid = "The selected linked real estate account id is invalid.")]
    linked_real_estate_account_id: Option<Uuid>,
}

impl ValidatesRequest for LoanSettingsFields {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        request.authenticated().await
    }

    async fn rules(&self, request: &Request, rules: Rules) -> laravel::Result<Rules> {
        if request.method().as_str() != "POST" {
            return Ok(rules);
        }

        let user: User = request.user().await?.or_abort(401)?;
        let complete_set = |others: [&str; 2]| [Rule::required_with([others[0], others[1], "loan_start_date"])];

        Ok(rules
            .field(
                "annual_interest_rate",
                complete_set(["loan_term_months", "original_amount"]),
            )
            .field(
                "loan_term_months",
                complete_set(["annual_interest_rate", "original_amount"]),
            )
            .field(
                "original_amount",
                complete_set(["annual_interest_rate", "loan_term_months"]),
            )
            .field(
                "linked_real_estate_account_id",
                (
                    Rule::exists(Account::id)
                        .filter(Account::user_id.eq(user.id) & Account::r#type.eq(AccountType::RealEstate)),
                    Rule::custom(LinkableProperty { user_id: user.id }),
                ),
            ))
    }
}

impl LoanSettingsFields {
    fn into_detail(self) -> LoanDetailFields {
        fn sent<T>(value: Option<T>) -> Sometimes<T> {
            value.map_or(Sometimes::Missing, Sometimes::Present)
        }

        LoanDetailFields {
            annual_interest_rate: sent(self.annual_interest_rate),
            loan_term_months: sent(self.loan_term_months),
            start_date: sent(self.loan_start_date),
            original_amount: sent(self.original_amount),
        }
    }
}

/// The property a new loan pays for needs a detail to hang the link off, and no other loan.
struct LinkableProperty {
    user_id: Uuid,
}

impl ValidationRule for LinkableProperty {
    async fn validate(&self, field: &Field<'_>) -> Result<(), RuleError> {
        let Some(property_id) = field.value.and_then(|value| value.as_str()?.parse::<Uuid>().ok()) else {
            return Ok(());
        };

        let is_users_property = Account::query()
            .filter(
                Account::id.eq(property_id)
                    & Account::user_id.eq(self.user_id)
                    & Account::r#type.eq(AccountType::RealEstate)
                    & Account::not_deleted(),
            )
            .exists()
            .await?;
        let detail = RealEstateDetail::query()
            .filter(RealEstateDetail::account_id.eq(property_id))
            .first()
            .await?;

        match detail {
            Some(detail) if is_users_property && detail.linked_loan_account_id.is_some() => {
                Err(field.reject(translate("The selected property is already linked to a loan.")))
            }
            Some(_) if is_users_property => Ok(()),
            _ => Err(field.reject(translate("The selected property cannot be linked."))),
        }
    }
}
