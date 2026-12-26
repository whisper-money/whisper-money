//! The tools that open and edit accounts, and record the balance of one. Bank-connected accounts
//! are born in the app, and what the sync owns of one stays the sync's.

use serde_json::{Value, json};

use super::listings::account_row;
use crate::actions::accounts::{self, DetailChanges};
use crate::enums::{AccountType, PropertyType, StatementFrequency};
use crate::http::handlers::api_v1::account_input::{self, AREA_UNITS, requested_type};
use crate::http::handlers::api_v1::accounts::reload;
use crate::http::handlers::api_v1::input::Validator;
use crate::http::handlers::api_v1::{balances, enum_values};
use crate::mcp::tool::{DESTRUCTIVE, Tool, ToolCall, WRITE, refused};
use crate::models::User;

/// `sharedSchema`: the arguments of a property, a loan and a credit card, which both tools take so
/// one call describes an account of any type, and the space.
fn with_details(mut own: Value) -> Value {
    let details = json!({
        "property_type": { "type": "string", "enum": enum_values(&PropertyType::ALL), "description": "real_estate only: what kind of property it is." },
        "address": { "type": "string", "description": "real_estate only: the property address." },
        "purchase_price": { "type": "integer", "description": "real_estate only: what it was bought for, in minor units. With purchase_date and balance, the value history in between is filled in." },
        "purchase_date": { "type": "string", "description": "real_estate only: purchase date, YYYY-MM-DD. Not in the future, not before 1900." },
        "area_value": { "type": "number", "description": "real_estate only: floor area." },
        "area_unit": { "type": "string", "enum": AREA_UNITS, "description": "real_estate only: unit of area_value." },
        "revaluation_percentage": { "type": "number", "description": "real_estate only: expected yearly revaluation, -100 to 100." },
        "notes": { "type": "string", "description": "real_estate only: free-text notes on the property." },
        "linked_loan_account_id": { "type": "string", "description": "real_estate only: id of the loan account that is this property's mortgage." },
        "annual_interest_rate": { "type": "number", "description": "loan only: yearly interest rate as a percentage, 0 to 100." },
        "loan_term_months": { "type": "integer", "description": "loan only: term in months, 1 to 600." },
        "original_amount": { "type": "integer", "description": "loan only: amount originally borrowed, in minor units." },
        "loan_start_date": { "type": "string", "description": "loan only: when the loan started, YYYY-MM-DD. Defaults to today." },
        "statement_closing_date": { "type": "string", "description": "credit_card only: a statement closing date, YYYY-MM-DD. Later cycles repeat from it at statement_frequency. Send with payment_due_date; both null clears them." },
        "payment_due_date": { "type": "string", "description": "credit_card only: when that statement is charged, YYYY-MM-DD. On or after the closing date, at most 45 days later on a monthly card and 7 on a weekly one." },
        "statement_frequency": { "type": "string", "enum": enum_values(&StatementFrequency::ALL), "description": "credit_card only: how often a statement closes, monthly (the default) or weekly. Left out, the stored one stays. Kept only on a card with statement dates or a credit limit." },
        "credit_limit": { "type": "integer", "description": "credit_card only: the card's credit limit, in minor units. null clears it." },
        "space": { "type": "string", "description": "Space id. Defaults to the personal space." },
    });
    if let (Value::Object(own), Value::Object(details)) = (&mut own, details) {
        own.extend(details);
    }

    own
}

// @parity mcp:tool:create_account
pub static CREATE_ACCOUNT: Tool = Tool {
    name: "create_account",
    description: "Create a manual account of any type, optionally with today's balance. Loans and properties take their own details. Bank-connected accounts cannot be created here: the user connects those in the app.",
    arguments: || {
        with_details(json!({
            "name": { "type": "string", "description": "Account name, as the user would call it." },
            "type": { "type": "string", "enum": enum_values(&AccountType::ALL), "description": "Account type. checking, credit_card, savings and others keep a transaction ledger; investment, retirement, loan and real_estate track a balance only." },
            "currency_code": { "type": "string", "description": "ISO currency code, e.g. EUR. The user's first account also sets the currency their whole account is reported in." },
            "bank_id": { "type": "string", "description": "Optional id of the bank this account is held at, for its name and logo. It does not connect anything." },
            "balance": { "type": "integer", "description": "Optional balance today, in the currency's minor units. On a loan or a property it is also what the generated balance history ends at. Refused on a credit card, which takes a credit_limit instead." },
            "linked_real_estate_account_id": { "type": "string", "description": "loan only: id of the real_estate account this loan is the mortgage of. The property must not already be linked to a loan." },
        }))
    },
    required: &["name", "type", "currency_code"],
    respond: |call| Box::pin(create_account(call)),
    ..WRITE
};

async fn create_account(mut call: ToolCall) -> laravel::Result<Value> {
    let kind = account_input::validate_tool_create(&call.user, &call.arguments).await?;
    let space = call.space().await?;
    let form = account_input::new_account(&call.arguments, kind, Some(space.id))?;
    let account = Box::pin(accounts::create(&call.user, form)).await?;
    // The first account sets the user's currency, which a card's usage is told in.
    let user = User::find_or_fail(call.user.id).await?;

    let mut shown = account_row(&reload(account.id).await?, &user).await?;
    // PHP answers without reading the column's default back.
    shown["ownership_percentage"] = Value::Null;

    Ok(json!({ "account": shown }))
}

// @parity mcp:tool:update_account
pub static UPDATE_ACCOUNT: Tool = Tool {
    name: "update_account",
    description: "Edit an account: name, type, currency, bank, ownership share and the loan/property details. Only the fields you pass change. On a bank-connected account only the name and ownership can change.",
    arguments: || {
        with_details(json!({
            "account_id": { "type": "string", "description": "Id of the account to edit." },
            "name": { "type": "string", "description": "New account name. The only descriptive field a bank-connected account accepts." },
            "type": { "type": "string", "enum": enum_values(&AccountType::ALL), "description": "New account type. On a connected account only checking, credit_card, savings and others are possible: the rest have no ledger for the sync to write into." },
            "currency_code": { "type": "string", "description": "New ISO currency code. Rejected on a connected account, where the currency comes from the bank." },
            "bank_id": { "type": "string", "description": "New bank id, or null to clear it. Rejected on a connected account, where the bank comes from the connection." },
            "ownership_percentage": { "type": "integer", "description": "The user's share of this account, 1-100. Below 100 the app counts only that slice in their figures, and past budgets are reweighed." },
            "ownership_applies_to_balance": { "type": "boolean", "description": "Whether the ownership share applies to the balance too, not just to transactions." },
        }))
    },
    required: &["account_id"],
    respond: |call| Box::pin(update_account(call)),
    ..DESTRUCTIVE
};

async fn update_account(mut call: ToolCall) -> laravel::Result<Value> {
    let space = call.space().await?;
    let mut account = call.account(&space, "account_id").await?;
    account_input::validate_tool_update(&call.user, &account, &call.arguments).await?;

    let changes = account_input::account_changes(&call.arguments)?;
    let kind = requested_type(&call.arguments).unwrap_or(account.r#type);
    let details = account_input::detail_changes(&call.arguments, kind);
    let has_loan = account.loan_detail().exists().await?;
    let written = account_input::refuse_empty_details(&call.arguments, kind, has_loan);
    let details = if written.is_ok() { details } else { DetailChanges::None };
    // Unlike the API's, the account stays saved when its details are refused.
    let missing = Box::pin(accounts::update(&mut account, changes, details)).await?;
    written?;
    if !missing.is_empty() {
        return Err(account_input::missing_loan_fields(missing).into());
    }

    Ok(json!({ "account": account_row(&reload(account.id).await?, &call.user).await? }))
}

// @parity mcp:tool:create_balance
pub static CREATE_BALANCE: Tool = Tool {
    name: "create_balance",
    description: "Record a balance snapshot on a non-connected (manual) account, replacing any snapshot for that date. Connected accounts are rejected: their balances come from the bank sync.",
    arguments: || {
        json!({
            "account_id": { "type": "string", "description": "Id of a non-connected (manual) account that is not a credit card." },
            "balance": { "type": "integer", "description": "Balance in the account currency's minor units (100 = 1.00 EUR, 1 = 1 COP, 1 = 0.00000001 BTC)." },
            "balance_date": { "type": "string", "description": "Snapshot date, YYYY-MM-DD. Defaults to today." },
            "invested_amount": { "type": "integer", "description": "Optional invested amount in the account currency's minor units, for investment accounts." },
            "space": { "type": "string", "description": "Space id. Defaults to the personal space." },
        })
    },
    required: &["account_id", "balance"],
    respond: |call| Box::pin(create_balance(call)),
    ..DESTRUCTIVE
};

async fn create_balance(mut call: ToolCall) -> laravel::Result<Value> {
    let mut validator = Validator::new(&call.arguments);
    balances::field_rules(&mut validator);
    validator.finish()?;

    let space = call.space().await?;
    let account = call.account(&space, "account_id").await?;
    if let Some(reason) = balances::unwritable(&account) {
        return Err(refused("account_id", reason));
    }

    let (mut balance, _) = balances::record(&account, &call.arguments).await?;
    if let Value::Object(balance) = &mut balance {
        balance.shift_remove("derived");
    }

    Ok(json!({ "balance": balance }))
}
