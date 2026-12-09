use laravel::prelude::*;
use serde::{Deserialize, Serialize};

/// Which import an account's saved import settings are for, stored in `account_import_configs.type`.
// @parity enum:App\Enums\ImportConfigType
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum ImportConfigType {
    Transaction,
    Balance,
    /// Which accounts a broker file went to last time, and what it was worth.
    Broker,
}

impl ImportConfigType {
    /// The kinds a file's columns are mapped for: a broker file has its own reader.
    pub const COLUMN_MAPPED: [Self; 2] = [Self::Transaction, Self::Balance];
}
