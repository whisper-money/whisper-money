//! `Api\V1\AccountController` (reading) with `AccountResource`: the caller's own accounts in a
//! space, archived ones included, a credit card with its limit, statement and usage.

use laravel::prelude::*;
use serde_json::{Value, json};

use super::cursor::{self, NEWEST_FIRST};
use super::input::ApiInput;
use super::{enum_value, owned, space_of};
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
