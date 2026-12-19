//! `Api\V1\AccountController` with `AccountResource`: the caller's own accounts in a space,
//! archived ones included, a credit card with its limit, statement and usage. An account is
//! written by hand here: a bank-connected one is born from the bank's consent flow in the app, and
//! what the sync owns of one stays the sync's. What a write takes is [`super::account_input`].

use laravel::db;
use laravel::prelude::*;
use laravel::str::Uuid;
use serde_json::{Value, json};

use super::account_input::{self, requested_type};
use super::cursor::{self, NEWEST_FIRST};
use super::input::ApiInput;
use super::{enum_value, owned, space_of};
use crate::actions::accounts;
use crate::models::concerns::SoftDeletes;
use crate::models::{Account, User, php_date};
use crate::services::credit_cards::CreditCardStatements;
use crate::space_resolver::owned_in_space;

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
// @parity route:POST /api/v1/accounts
// @parity form-request:App\Http\Requests\Api\V1\StoreAccountRequest
pub async fn store(Authenticated(mut user): Authenticated<User>, mut request: Request) -> laravel::Result<Response> {
    let input = ApiInput::read(&mut request).await?;
    let kind = account_input::validate_store(&user, &input).await?;
    let space = space_of(&mut user, &input).await?;

    let form = account_input::new_account(&input, kind, space.id)?;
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
// @parity route:PATCH /api/v1/accounts/{account}
// @parity form-request:App\Http\Requests\Api\V1\UpdateAccountRequest
pub async fn update(
    Authenticated(mut user): Authenticated<User>,
    Params(id): Params<String>,
    mut request: Request,
) -> laravel::Result<Json<Value>> {
    let input = ApiInput::read(&mut request).await?;
    let space = space_of(&mut user, &input).await?;
    let mut account = owned(Account::query(), &user, &space, &id).await?;
    account_input::validate_update(&user, &account, &input).await?;

    let changes = account_input::account_changes(&input);
    let (details, loan_start_refused) =
        account_input::detail_changes(&input, requested_type(&input).unwrap_or(account.r#type))?;
    db::transaction(async |_| {
        let missing = Box::pin(accounts::update(&mut account, changes, details)).await?;
        if missing.is_empty() {
            // The loan detail was written, and PHP's write of its start date fails.
            if loan_start_refused {
                laravel::abort!(500);
            }
            return Ok(());
        }

        Err(account_input::missing_loan_fields(missing).into())
    })
    .await?;
    let account = reload(account.id).await?;

    Ok(Json(json!({ "data": resource(&account, &user).await? })))
}

/// `AccountResource`. A credit card carries its detail, the estimate of its next charge and what
/// is in use of it, without the day-by-day series the app's chart reads.
// @parity api-resource:App\Http\Resources\V1\AccountResource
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
