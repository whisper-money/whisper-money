//! `App\Services\Banking\TransactionSettlement`: whether an Enable Banking payload is the settled
//! delivery of a transaction or an earlier, un-settled form of the same one.
//!
//! Banks signal it in one of two fields, never both: `status` gates the import in the transaction
//! sync, `bank_transaction_code` is canonicalized into the content hash of the fingerprint.

use serde_json::Value;

/// Statuses of a delivery that has not settled: pending, a card hold, scheduled, cancelled and
/// rejected. The settled `BOOK` copy, or nothing at all for the last two, comes later.
const UNSETTLED_STATUSES: [&str; 5] = ["PDNG", "HOLD", "SCHD", "CNCL", "RJCT"];

/// The un-posted form of a card payment, and the settled form of the same purchase: N26 flips this
/// one field between its two deliveries.
const PENDING_CARD_CODE: [&str; 2] = ["MCRD", "UPCT"];
const SETTLED_CARD_CODE: [&str; 2] = ["CCRD", "POSD"];

/// Whether the bank is handing over a delivery that has not settled, so the sync waits for the
/// booked copy instead of storing both.
#[must_use]
pub fn is_unsettled(data: &Value) -> bool {
    data["status"]
        .as_str()
        .is_some_and(|status| UNSETTLED_STATUSES.contains(&status))
}

/// The settled form of a card payment code, so the un-posted delivery of a purchase hashes as the
/// settled one does. Any other code stays as it is, still telling transactions apart.
#[must_use]
pub fn canonical_card_code(code: [String; 2]) -> [String; 2] {
    if code == PENDING_CARD_CODE {
        SETTLED_CARD_CODE.map(ToOwned::to_owned)
    } else {
        code
    }
}
