use laravel::prelude::*;
use serde::{Deserialize, Serialize};

/// Why SES told us to stop mailing an address, stored in `suppressed_email_addresses.reason`.
// @parity enum:App\Enums\SuppressionReason
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum SuppressionReason {
    Bounce,
    Complaint,
}
