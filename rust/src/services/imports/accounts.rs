//! The accounts side of a full import: the accounts `ImportPlanValidator` lets an import write
//! into.

use laravel::db::Condition;
use laravel::str::Uuid;

use crate::enums::AccountType;
use crate::models::Account;
use crate::models::concerns::{BelongsToSpace, SoftDeletes};

/// The account types an import may create or write into: those that keep a ledger.
pub const TRANSACTIONAL_TYPES: [AccountType; 4] = [
    AccountType::Checking,
    AccountType::Savings,
    AccountType::CreditCard,
    AccountType::Others,
];

/// The accounts an import may write into: the user's own live manual ones in the space, not
/// archived, that keep a ledger (`ImportPlanValidator::mappableAccounts`).
#[must_use]
pub fn mappable(user_id: Uuid, space_id: Option<Uuid>) -> Condition {
    let space = space_id.map_or_else(|| Account::space_id.is_null(), Account::for_space);

    Account::user_id.eq(user_id)
        & space
        & Account::banking_connection_id.is_null()
        & Account::archived_at.is_null()
        & Account::r#type.is_in(TRANSACTIONAL_TYPES)
        & Account::not_deleted()
}
