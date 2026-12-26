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

impl ImportConfigType {
    pub const ALL: [Self; 3] = [Self::Transaction, Self::Balance, Self::Broker];

    #[must_use]
    pub const fn value(self) -> &'static str {
        match self {
            Self::Transaction => "transaction",
            Self::Balance => "balance",
            Self::Broker => "broker",
        }
    }
}

/// The broker a file comes from, kept in a broker import config's `broker`.
// @parity enum:App\Enums\BrokerImportKind
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum BrokerImportKind {
    #[serde(rename = "trade_republic")]
    TradeRepublic,
    #[serde(rename = "myinvestor_cash")]
    MyInvestorCash,
    #[serde(rename = "myinvestor_securities")]
    MyInvestorSecurities,
    #[serde(rename = "criptan")]
    Criptan,
    #[serde(rename = "myinvestor_fund")]
    MyInvestorFund,
}

impl BrokerImportKind {
    pub const ALL: [Self; 5] = [
        Self::TradeRepublic,
        Self::MyInvestorCash,
        Self::MyInvestorSecurities,
        Self::Criptan,
        Self::MyInvestorFund,
    ];

    #[must_use]
    pub const fn value(self) -> &'static str {
        match self {
            Self::TradeRepublic => "trade_republic",
            Self::MyInvestorCash => "myinvestor_cash",
            Self::MyInvestorSecurities => "myinvestor_securities",
            Self::Criptan => "criptan",
            Self::MyInvestorFund => "myinvestor_fund",
        }
    }
}
