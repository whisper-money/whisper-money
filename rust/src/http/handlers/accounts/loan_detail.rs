//! `LoanDetailController`: editing a loan's terms, or giving them to a loan that had none.

use laravel::prelude::*;
use laravel::validation::ValidRequest;

use crate::actions::account_details::{self, LoanDetailFields};
use crate::http::redirects::back_or;
use crate::models::{Account, AccountBalance, AccountPolicy, LoanDetail, User};

/// Updates the loan's terms, or creates them when the loan had none, which takes all of them, and
/// draws its balance history from its start to its latest balance. Back to where the form was
/// sent from rather than to the loan's page: a mortgage is edited from its property's page.
// @parity route:PATCH /accounts/{account}/loan-detail
pub async fn update(
    Authenticated(user): Authenticated<User>,
    account: Account,
    input: ValidRequest<LoanDetailFields>,
) -> laravel::Result<Redirect> {
    let (fields, request) = input.into_parts();
    user.authorize(AccountPolicy::update, &account).await?;
    let back = back_or(&request, &super::show_url(&account));

    if let Some(mut detail) = account.loan_detail().first().await? {
        detail.update().fill(fields).await?;
        return Ok(back);
    }

    let missing = fields.missing_for_creation(true);
    if !missing.is_empty() {
        return Ok(back.with_errors(crate::http::handlers::required_errors(&missing)));
    }

    let detail = LoanDetail::create().account_id(account.id).fill(fields).await?;
    let latest_balance = account
        .balances()
        .order_by(AccountBalance::balance_date.desc())
        .value(AccountBalance::balance)
        .await?;
    if let Some(latest_balance) = latest_balance {
        account_details::generate_loan_history(&account, &detail, latest_balance).await?;
    }

    Ok(back)
}
