//! `App\Services\Ai\UncategorizedTransactionMatcher`: how many of a user's uncategorized
//! transactions a candidate rule condition would catch, the measure that keeps a learned or
//! suggested rule from filing too much at once.
//!
//! Partial: only the counts the rules learned from corrections read (`total`, `countMatchingAll`);
//! the rest comes with the rule suggestions (D5c).

use laravel::db::{self, Condition};
use laravel::str::Uuid;

use crate::models::Transaction;
use crate::models::concerns::SoftDeletes;
use crate::support::php_str;

/// A field a condition reads, one of `ALLOWED_FIELDS`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Description,
    CreditorName,
    DebtorName,
}

/// How a condition compares the field with its token.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operator {
    Equals,
    Contains,
}

impl Field {
    /// The column, which is also the variable a rule reads it as.
    #[must_use]
    pub fn column(self) -> &'static str {
        match self {
            Self::Description => "description",
            Self::CreditorName => "creditor_name",
            Self::DebtorName => "debtor_name",
        }
    }

    /// The transaction's value of the field, empty when unset.
    #[must_use]
    pub fn value_of(self, transaction: &Transaction) -> &str {
        match self {
            Self::Description => &transaction.description,
            Self::CreditorName => transaction.creditor_name.as_deref().unwrap_or_default(),
            Self::DebtorName => transaction.debtor_name.as_deref().unwrap_or_default(),
        }
    }
}

/// One candidate condition: `{field, operator, token}`.
#[derive(Clone, Debug)]
pub struct TokenCondition {
    pub field: Field,
    pub operator: Operator,
    pub token: String,
}

/// How many of the user's uncategorized transactions there are: `total()`.
///
/// # Errors
///
/// Fails when the transactions can't be counted.
pub async fn total(user_id: Uuid) -> laravel::Result<u64> {
    Transaction::query().filter(uncategorized(user_id)).count().await
}

/// How many of the user's uncategorized transactions match every condition, a blank token's left
/// out; none when no condition is left: `countMatchingAll()`.
///
/// # Errors
///
/// Fails when the transactions can't be counted.
pub async fn count_matching_all(user_id: Uuid, conditions: &[TokenCondition]) -> laravel::Result<u64> {
    let Some(matching) = all_of(user_id, conditions) else {
        return Ok(0);
    };

    Transaction::query().filter(matching).count().await
}

/// The user's uncategorized transactions matching every condition with a token, or `None` when no
/// condition has one.
fn all_of(user_id: Uuid, conditions: &[TokenCondition]) -> Option<Condition> {
    let valid: Vec<&TokenCondition> = conditions
        .iter()
        .filter(|condition| !php_str::trim(&condition.token).is_empty())
        .collect();
    if valid.is_empty() {
        return None;
    }

    Some(
        valid
            .into_iter()
            .fold(uncategorized(user_id), |query, condition| query & matches(condition)),
    )
}

fn uncategorized(user_id: Uuid) -> Condition {
    Transaction::user_id.eq(user_id) & Transaction::category_id.is_null() & Transaction::not_deleted()
}

/// `LOWER(field) = token` or `LOWER(field) LIKE %token%`, the token trimmed and lowercased.
fn matches(condition: &TokenCondition) -> Condition {
    let token = php_str::trim(&condition.token).to_lowercase();
    let pattern = match condition.operator {
        Operator::Equals => token,
        Operator::Contains => format!("%{}%", escape_like(&token)),
    };

    // `db::raw!` takes a literal, so each column has its own arm.
    match (condition.field, condition.operator) {
        (Field::Description, Operator::Equals) => db::raw!("LOWER(description) = {pattern}").into(),
        (Field::Description, Operator::Contains) => db::raw!("LOWER(description) LIKE {pattern}").into(),
        (Field::CreditorName, Operator::Equals) => db::raw!("LOWER(creditor_name) = {pattern}").into(),
        (Field::CreditorName, Operator::Contains) => db::raw!("LOWER(creditor_name) LIKE {pattern}").into(),
        (Field::DebtorName, Operator::Equals) => db::raw!("LOWER(debtor_name) = {pattern}").into(),
        (Field::DebtorName, Operator::Contains) => db::raw!("LOWER(debtor_name) LIKE {pattern}").into(),
    }
}

fn escape_like(value: &str) -> String {
    value.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_")
}
