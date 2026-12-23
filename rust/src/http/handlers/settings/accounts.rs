//! `App\Http\Controllers\Settings\AccountController`: creating, editing and deleting an account
//! from the accounts page. The old "Manage accounts" page it replaced is a redirect now.

use laravel::db;
use laravel::model::update;
use laravel::prelude::*;

use crate::actions::account_details::CreditCardChanges;
use crate::actions::accounts::{self, DetailChanges, NewAccount};
use crate::enums::AccountType;
use crate::http::handlers::api_v1::account_input;
use crate::http::handlers::api_v1::input::{ApiInput, int_value};
use crate::http::handlers::{required_errors, translate};
use crate::http::redirects::{back, previous_path};
use crate::models::concerns::SoftDeletes;
use crate::models::{Account, AccountPolicy, Transaction, User};

// @parity route:GET /settings/accounts
pub async fn index() -> Redirect {
    Redirect::to(laravel::url::to("/accounts")).permanent()
}

/// Creates the account and sends the user back to the page they were on, or answers a JSON
/// request (the onboarding form) with the account, without the `user` PHP leaves loaded in it, which
/// no client reads.
// @parity route:POST /settings/accounts
pub async fn store(Authenticated(user): Authenticated<User>, mut request: Request) -> laravel::Result<Response> {
    let input = ApiInput::read(&mut request).await?;
    let kind = account_input::validate_settings_store(&user, &input).await?;
    let mut account = accounts::create(
        &user,
        NewAccount {
            invested_amount: input
                .filled("invested_amount", |value| Some(int_value(value)))
                .present()
                .copied(),
            // Its statement dates are set from the card's page.
            credit_card: CreditCardChanges {
                credit_limit: input.sent("credit_limit", |value| Some(int_value(value))),
                ..CreditCardChanges::default()
            },
            ..account_input::new_account(&input, kind, None)?
        },
    )
    .await?;

    if request.wants_json() {
        if kind == AccountType::CreditCard && input.has("credit_limit") {
            std::slice::from_mut(&mut account)
                .load(Account::credit_card_detail)
                .await?;
        }
        return Ok((StatusCode::CREATED, Json(account)).into_response());
    }

    Ok(Redirect::to(laravel::url::to(&previous_path(&request))).into_response())
}

/// Edits the account and the detail of its type. A credit card's is edited from the card's page.
// @parity route:PATCH /settings/accounts/{account}
pub async fn update(
    Authenticated(user): Authenticated<User>,
    mut account: Account,
    mut request: Request,
) -> laravel::Result<Redirect> {
    let input = ApiInput::read(&mut request).await?;
    let kind = account_input::validate_settings_update(&user, &account, &input).await?;
    user.authorize(AccountPolicy::update, &account).await?;

    let details = match kind {
        AccountType::CreditCard => DetailChanges::None,
        kind => account_input::detail_changes(&input, kind),
    };
    let missing_loan_fields = accounts::update(&mut account, account_input::account_changes(&input)?, details).await?;
    if !missing_loan_fields.is_empty() {
        return Ok(back(&request).with_errors(required_errors(&missing_loan_fields)));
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
