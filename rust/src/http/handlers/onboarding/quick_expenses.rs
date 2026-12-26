//! `OnboardingController::quickExpenses`: the import step's way out for someone with no file at
//! hand, their main monthly expenses typed in as rough figures and stored as last month's
//! transactions on the account they just created, so the reveal has a month of spending to show.

use laravel::prelude::*;
use laravel::validation::{InvalidInput, Valid};
use serde_json::json;

use super::manual_account;
use crate::enums::QuickExpense;
use crate::http::handlers::translate;
use crate::http::middleware::current_language;
use crate::models::User;
use crate::services::estimate_transactions;

/// `StoreOnboardingQuickExpensesRequest`.
// @parity form-request:App\Http\Requests\StoreOnboardingQuickExpensesRequest
#[laravel::input]
#[validate(anyone)]
pub struct QuickExpenses {
    #[validate(required, uuid)]
    account_id: String,
    #[validate(required, min_items(1), max_items(8))]
    expenses: Vec<QuickExpenseAmount>,
}

#[laravel::input]
pub struct QuickExpenseAmount {
    #[validate(required)]
    kind: QuickExpense,
    /// In the minor units of the account's currency. The ceiling keeps a hand-rolled request from
    /// writing something absurd.
    #[validate(required, min_value(1), max_value(100_000_000_000))]
    amount: i64,
}

impl QuickExpenses {
    /// The amounts by kind, once each kind is known to be sent once (`distinct`, which PHP reports
    /// on every repeated item).
    fn amounts(&self) -> laravel::Result<Vec<(QuickExpense, i64)>> {
        let mut errors = InvalidInput::new();
        for (index, expense) in self.expenses.iter().enumerate() {
            let repeated = self
                .expenses
                .iter()
                .enumerate()
                .any(|(other, sent)| other != index && sent.kind == expense.kind);
            if repeated {
                errors.add(
                    format!("expenses.{index}.kind"),
                    translate("The :attribute field has a duplicate value.")
                        .replace(":attribute", &format!("expenses.{index}.kind")),
                );
            }
        }
        if !errors.is_empty() {
            return Err(errors.into());
        }

        Ok(self
            .expenses
            .iter()
            .map(|expense| (expense.kind, expense.amount))
            .collect())
    }
}

/// Only on an account that takes movements by hand: a connected one gets its history from the
/// bank, and an estimate there would sit beside it.
// @parity route:POST /onboarding/quick-expenses
pub async fn store(
    Authenticated(user): Authenticated<User>,
    Valid(form): Valid<QuickExpenses>,
) -> laravel::Result<Response> {
    let amounts = form.amounts()?;
    let account = manual_account(&user, &form.account_id).await?;

    let created = estimate_transactions::record(&user, &account, &amounts, &current_language()).await?;

    Ok((StatusCode::CREATED, Json(json!({ "count": created.len() }))).into_response())
}
