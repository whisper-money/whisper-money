//! `App\Services\Ai\CategorizationSignals`: what a categorization backend is told about one
//! transaction.

use serde_json::{Map, Value, json};

use crate::models::Transaction;
use crate::support::money;

/// The text is the description the bank or the import delivered, which the rules learned from the
/// answer match on; the user's own name for a renamed row rides along as a hint of what it is.
#[must_use]
pub fn of(transaction: &Transaction) -> Map<String, Value> {
    let mut signals = Map::from_iter([("text".to_owned(), json!(transaction.source_text()))]);
    if transaction.is_description_edited() {
        signals.insert("user_description".to_owned(), json!(transaction.description));
    }
    signals.extend([
        (
            "amount".to_owned(),
            json!(money::to_major(transaction.amount, &transaction.currency_code)),
        ),
        (
            "direction".to_owned(),
            json!(if transaction.amount < 0 { "outflow" } else { "inflow" }),
        ),
        ("creditor_name".to_owned(), json!(transaction.creditor_name)),
        ("debtor_name".to_owned(), json!(transaction.debtor_name)),
    ]);

    signals
}
