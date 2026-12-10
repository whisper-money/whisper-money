//! `CreditCardDetailController`: a credit card's limit and statement dates.

use laravel::prelude::*;
use laravel::time::civil::Date;
use laravel::validation::{
    Field, Rule, RuleError, Rules, Sometimes, ValidRequest, ValidatesRequest, ValidationRule, invalid,
};

use super::owns_routed_account;
use crate::actions::account_details::{self, CreditCardChanges};
use crate::enums::{AccountType, StatementFrequency};
use crate::models::{Account, AccountPolicy, CreditCardDetail, User};

/// `UpdateCreditCardDetailRequest`: the limit and the statement dates, each optional and cleared by
/// a null, the two dates together. Only the card's owner gets this far, since the rules read the
/// card's stored detail.
// @parity form-request:App\Http\Requests\UpdateCreditCardDetailRequest
#[laravel::input]
pub struct UpdateCreditCardDetail {
    #[validate(
        required_with(payment_due_date),
        invalid = "The statement closing date field must match the format Y-m-d."
    )]
    statement_closing_date: Sometimes<Option<Date>>,
    #[validate(
        required_with(statement_closing_date),
        invalid = "The payment due date field must match the format Y-m-d."
    )]
    payment_due_date: Sometimes<Option<Date>>,
    #[validate(bail, invalid = "The selected statement frequency is invalid.")]
    statement_frequency: Option<StatementFrequency>,
    #[validate(
        min_value(1),
        max_value(1_000_000_000_000_000),
        invalid = "The credit limit field must be an integer."
    )]
    credit_limit: Sometimes<Option<i64>>,
}

impl ValidatesRequest for UpdateCreditCardDetail {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        owns_routed_account(request).await
    }

    async fn rules(&self, request: &Request, rules: Rules) -> laravel::Result<Rules> {
        let account: Account = request.model("account").await?;
        let stored = account.credit_card_detail().first().await?;
        let due_within_cycle = || Rule::custom(PaymentDueAfterStatementClosing { stored: stored.clone() });

        // `required_with` skips a field the request leaves out, which PHP checks all the same...
        if self.statement_closing_date.is_missing() && self.payment_due_date.present().is_some_and(Option::is_some) {
            invalid!(statement_closing_date => "The statement closing date field is required when payment due date is present.");
        }
        if self.payment_due_date.is_missing() && self.statement_closing_date.present().is_some_and(Option::is_some) {
            invalid!(payment_due_date => "The payment due date field is required when statement closing date is present.");
        }

        Ok(rules
            .field("payment_due_date", [due_within_cycle()])
            .field("statement_frequency", [due_within_cycle()]))
    }
}

/// Sets the card's limit and statement dates. The dates become the anchor every later cycle is
/// projected from.
// @parity route:PATCH /accounts/{account}/credit-card-detail
pub async fn update(
    Authenticated(user): Authenticated<User>,
    account: Account,
    input: ValidRequest<UpdateCreditCardDetail>,
) -> laravel::Result<Redirect> {
    let (form, _) = input.into_parts();
    ensure_credit_card(&user, &account).await?;

    let changes = CreditCardChanges {
        statement_closing_date: form.statement_closing_date,
        payment_due_date: form.payment_due_date,
        credit_limit: form.credit_limit,
        statement_frequency: form.statement_frequency,
    };
    account_details::sync_credit_card_detail(&account, changes).await?;

    Ok(super::to_show(&account))
}

/// Forgets the statement dates, which takes the estimate back to its empty state. The limit stays.
// @parity route:DELETE /accounts/{account}/credit-card-detail
pub async fn destroy(Authenticated(user): Authenticated<User>, account: Account) -> laravel::Result<Redirect> {
    ensure_credit_card(&user, &account).await?;

    let changes = CreditCardChanges {
        statement_closing_date: Sometimes::Present(None),
        payment_due_date: Sometimes::Present(None),
        ..CreditCardChanges::default()
    };
    account_details::sync_credit_card_detail(&account, changes).await?;

    Ok(super::to_show(&account))
}

async fn ensure_credit_card(user: &User, account: &Account) -> laravel::Result<()> {
    user.authorize(AccountPolicy::update, account).await?;
    if account.r#type != AccountType::CreditCard {
        return Err(laravel::abort(404));
    }

    Ok(())
}

/// `App\Rules\PaymentDueAfterStatementClosing`: a statement is charged on or after the day it
/// closes, and within the days its frequency allows. What is checked is what the card ends up
/// with: a field the request leaves out keeps its stored value, and so does a null frequency. It
/// sits on both the due date and the frequency, and reports once, on the due date when sent.
struct PaymentDueAfterStatementClosing {
    stored: Option<CreditCardDetail>,
}

impl ValidationRule for PaymentDueAfterStatementClosing {
    async fn validate(&self, field: &Field<'_>) -> Result<(), RuleError> {
        let due_date_sent = field.get("payment_due_date").is_some();
        if field.name != "payment_due_date" && due_date_sent {
            return Ok(());
        }

        let closing_date = self.sent_or_stored(field, "statement_closing_date", |detail| detail.statement_closing_date);
        let due_date = self.sent_or_stored(field, "payment_due_date", |detail| detail.payment_due_date);
        let (Some(closing_date), Some(due_date)) = (closing_date, due_date) else {
            return Ok(());
        };

        if due_date < closing_date {
            return Err(field.reject("The payment due date can't be before the statement closing date."));
        }

        let max_days_to_pay = self.frequency(field).max_days_to_pay();
        if i64::from((due_date - closing_date).get_days()) > max_days_to_pay {
            return Err(field.reject(
                laravel::validation::Message::new(
                    "The payment due date must be within :days days of the statement closing date.",
                )
                .with("days", max_days_to_pay.to_string()),
            ));
        }

        Ok(())
    }
}

impl PaymentDueAfterStatementClosing {
    fn sent_or_stored(
        &self,
        field: &Field<'_>,
        key: &str,
        stored: impl Fn(&CreditCardDetail) -> Option<Date>,
    ) -> Option<Date> {
        match field.get(key) {
            Some(value) => value.as_str().and_then(|value| value.parse().ok()),
            None => self.stored.as_ref().and_then(stored),
        }
    }

    fn frequency(&self, field: &Field<'_>) -> StatementFrequency {
        field
            .get("statement_frequency")
            .and_then(|value| serde_json::from_value(serde_json::Value::from(value.as_str()?)).ok())
            .or_else(|| self.stored.as_ref().map(|detail| detail.statement_frequency))
            .unwrap_or_default()
    }
}
