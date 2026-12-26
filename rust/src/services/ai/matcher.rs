//! `App\Services\Ai\UncategorizedTransactionMatcher`: how many of a user's uncategorized
//! transactions a candidate rule condition would catch, the measure that keeps a learned or
//! suggested rule from filing too much at once, and what a reviewed suggestion would file.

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

impl Operator {
    /// The operators a client may send.
    pub const NAMES: [&str; 2] = ["contains", "equals"];

    /// How the matcher reads a stored or sent operator: `equals`, or else `contains`.
    #[must_use]
    pub fn parse(name: &str) -> Self {
        if name == "equals" { Self::Equals } else { Self::Contains }
    }

    /// The operator as a rule suggestion stores it.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Equals => "equals",
            Self::Contains => "contains",
        }
    }
}

impl Field {
    /// `ALLOWED_FIELDS`: the columns a condition may read.
    pub const NAMES: [&str; 3] = ["description", "creditor_name", "debtor_name"];

    /// `ALLOWED_FIELDS`: the field a column name names, `None` for any other.
    #[must_use]
    pub fn parse(column: &str) -> Option<Self> {
        match column {
            "description" => Some(Self::Description),
            "creditor_name" => Some(Self::CreditorName),
            "debtor_name" => Some(Self::DebtorName),
            _ => None,
        }
    }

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

/// How many of the user's uncategorized transactions match one condition, none when its token is
/// blank: `countMatching()`.
///
/// # Errors
///
/// Fails when the transactions can't be counted.
pub async fn count_matching(user_id: Uuid, condition: &TokenCondition) -> laravel::Result<u64> {
    if php_str::trim(&condition.token).is_empty() {
        return Ok(0);
    }

    Transaction::query()
        .filter(uncategorized(user_id) & matches(condition))
        .count()
        .await
}

/// The user's uncategorized transactions matching one condition, the most recent first, at most
/// `limit` of them; none when its token is blank: `matching()`.
///
/// # Errors
///
/// Fails when the transactions can't be read.
pub async fn matching(user_id: Uuid, condition: &TokenCondition, limit: u64) -> laravel::Result<Vec<Transaction>> {
    if php_str::trim(&condition.token).is_empty() {
        return Ok(Vec::new());
    }

    Transaction::query()
        .filter(uncategorized(user_id) & matches(condition))
        .order_by(Transaction::transaction_date.desc())
        .order_by(Transaction::id.desc())
        .limit(limit)
        .get()
        .await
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

/// How many of the user's uncategorized transactions match any of the conditions, a blank token's
/// left out; none when no condition is left: `countMatchingAny()`.
///
/// # Errors
///
/// Fails when the transactions can't be counted.
pub async fn count_matching_any(user_id: Uuid, conditions: &[TokenCondition]) -> laravel::Result<u64> {
    let Some(matching) = any_of(user_id, conditions) else {
        return Ok(0);
    };

    Transaction::query().filter(matching).count().await
}

/// The user's uncategorized transactions matching any of the conditions, the most recent first, at
/// most `limit` of them when given; none when no condition has a token: `matchingAny()`.
///
/// # Errors
///
/// Fails when the transactions can't be read.
pub async fn matching_any(
    user_id: Uuid,
    conditions: &[TokenCondition],
    limit: Option<u64>,
) -> laravel::Result<Vec<Transaction>> {
    let Some(matching) = any_of(user_id, conditions) else {
        return Ok(Vec::new());
    };

    let mut query = Transaction::query()
        .filter(matching)
        .order_by(Transaction::transaction_date.desc())
        .order_by(Transaction::id.desc());
    if let Some(limit) = limit {
        query = query.limit(limit);
    }

    query.get().await
}

/// The conditions whose token isn't blank.
fn with_token(conditions: &[TokenCondition]) -> Vec<&TokenCondition> {
    conditions
        .iter()
        .filter(|condition| !php_str::trim(&condition.token).is_empty())
        .collect()
}

/// The user's uncategorized transactions matching any condition with a token, or `None` when no
/// condition has one.
fn any_of(user_id: Uuid, conditions: &[TokenCondition]) -> Option<Condition> {
    let mut valid = with_token(conditions).into_iter();
    let first = matches(valid.next()?);

    Some(uncategorized(user_id) & valid.fold(first, |any, condition| any | matches(condition)))
}

/// The user's uncategorized transactions matching every condition with a token, or `None` when no
/// condition has one.
fn all_of(user_id: Uuid, conditions: &[TokenCondition]) -> Option<Condition> {
    let valid = with_token(conditions);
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

/// `LOWER(field) = token` or `LOWER(field) LIKE %token%`, the token trimmed and lowercased. A
/// rule's `description` matches the text the transaction arrived with, not the user's rename.
fn matches(condition: &TokenCondition) -> Condition {
    let token = php_str::trim(&condition.token).to_lowercase();
    let pattern = match condition.operator {
        Operator::Equals => token,
        Operator::Contains => format!("%{}%", escape_like(&token)),
    };

    // `db::raw!` takes a literal, so each column has its own arm.
    match (condition.field, condition.operator) {
        (Field::Description, Operator::Equals) => {
            db::raw!("LOWER(COALESCE(source_description, description)) = {pattern}").into()
        }
        (Field::Description, Operator::Contains) => {
            db::raw!("LOWER(COALESCE(source_description, description)) LIKE {pattern}").into()
        }
        (Field::CreditorName, Operator::Equals) => db::raw!("LOWER(creditor_name) = {pattern}").into(),
        (Field::CreditorName, Operator::Contains) => db::raw!("LOWER(creditor_name) LIKE {pattern}").into(),
        (Field::DebtorName, Operator::Equals) => db::raw!("LOWER(debtor_name) = {pattern}").into(),
        (Field::DebtorName, Operator::Contains) => db::raw!("LOWER(debtor_name) LIKE {pattern}").into(),
    }
}

fn escape_like(value: &str) -> String {
    value.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_")
}
