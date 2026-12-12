//! What AI categorization decided for a transaction.

use laravel::str::Uuid;

use crate::models::Transaction;

/// `App\Services\Ai\CategorizationOutcome`: the category the model chose for a transaction (resolved
/// to a real id), how sure it was, whether the merchant is safe to turn into a rule, and whether the
/// category was applied (it cleared the label bar).
#[derive(Clone, Debug)]
pub struct CategorizationOutcome {
    pub transaction: Transaction,
    pub category_id: Uuid,
    pub confidence: f64,
    pub merchant_unambiguous: bool,
    pub applied: bool,
}
