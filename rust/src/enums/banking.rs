use laravel::prelude::*;
use serde::{Deserialize, Serialize};

use crate::enums::{AccountType, PlanFeature, TransactionSource};

/// Where a bank connection stands, stored in `banking_connections.status`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum BankingConnectionStatus {
    Pending,
    AwaitingMapping,
    Active,
    Expired,
    Revoked,
    Error,
}

/// Why a bank connection stopped syncing until its owner acts, stored in
/// `banking_connections.action_required_reason`. Only failures the user has to fix land here; an
/// outage our retries ride out never does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
pub enum BankingConnectionActionReason {
    /// The consent the bank granted ran out, or the bank ended the session.
    #[serde(rename = "consent_expired")]
    ConsentExpired,
    /// The provider rejected the connection's credentials.
    #[serde(rename = "auth_failed")]
    AuthFailed,
    /// The sync failed for every scheduled retry, which have now run out.
    #[serde(rename = "sync_failing")]
    SyncKeepsFailing,
    /// The bank has answered every sync with an error for over a day while syncing its other
    /// customers: the session we hold with it is stuck, and reconnecting starts a new one.
    #[serde(rename = "bank_rejecting")]
    BankKeepsRejecting,
}

impl BankingConnectionActionReason {
    /// The status the connection is left in.
    #[must_use]
    pub const fn status(self) -> BankingConnectionStatus {
        match self {
            Self::ConsentExpired => BankingConnectionStatus::Expired,
            Self::AuthFailed | Self::SyncKeepsFailing | Self::BankKeepsRejecting => BankingConnectionStatus::Error,
        }
    }

    /// The reasons that hand the connection to the user and still keep it in the scheduled syncs: a
    /// bank that keeps rejecting may recover before the user gets round to reconnecting.
    pub const STAYING_IN_SCHEDULED_ROTATION: [Self; 1] = [Self::BankKeepsRejecting];

    #[must_use]
    pub fn leaves_scheduled_rotation(self) -> bool {
        !Self::STAYING_IN_SCHEDULED_ROTATION.contains(&self)
    }
}

/// What the user does to bring a connection that needs them back: renew the consent at the bank, or
/// paste new API credentials.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BankingConnectionUserAction {
    Reconnect,
    UpdateCredentials,
}

/// How one sync attempt ended, stored in `banking_sync_logs.status`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum BankingSyncLogStatus {
    Success,
    Failed,
    Skipped,
}

/// Who a bank connection goes through, stored in `banking_connections.provider`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "lowercase")]
pub enum BankingProvider {
    IndexaCapital,
    Binance,
    Bitpanda,
    Kraken,
    Coinbase,
    InteractiveBrokers,
    Wise,
    EnableBanking,
}

/// What asked for a banking sync, recorded as `metadata['trigger']` on every sync log. `Scheduled`
/// is the job's default, so an unlabelled dispatch never inflates an on-demand trigger.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum BankingSyncTrigger {
    /// The six-hourly sweep, and anything that forgot to say otherwise.
    #[default]
    Scheduled,
    /// The Sync button on the connections page.
    Manual,
    /// A bank connected for the first time.
    Connect,
    /// An expired or revoked connection re-authorized by the user.
    Reconnect,
    /// The user finished mapping the bank's accounts onto ours.
    AccountMapping,
    /// A single account linked to an existing connection.
    AccountLinked,
    /// New API credentials saved for a key-based provider.
    CredentialsUpdated,
    /// The user opened the app. An Enable Banking sync sends their PSU headers, so the bank counts it as
    /// an online fetch rather than one of its four daily background ones.
    AppOpened,
    /// `banking:sync` run by hand against specific users or connections.
    Command,
}

/// A credential a provider collects: the request input it comes in, and the encrypted
/// `banking_connections` column it is stored in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CredentialField {
    pub input: &'static str,
    pub column: &'static str,
    pub rule: CredentialRule,
}

/// What a credential input must be beyond `required|string`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CredentialRule {
    /// `min:N`.
    Min(usize),
    /// Coinbase's key name: `regex:` an `organizations/{org}/apiKeys/{key}` path or a bare UUID.
    CoinbaseKeyName,
}

const API_TOKEN: CredentialField = CredentialField {
    input: "api_token",
    column: "api_token",
    rule: CredentialRule::Min(10),
};
const API_KEY: CredentialField = CredentialField {
    input: "api_key",
    column: "api_token",
    rule: CredentialRule::Min(10),
};
const API_SECRET: CredentialField = CredentialField {
    input: "api_secret",
    column: "api_secret",
    rule: CredentialRule::Min(10),
};
const API_KEY_NAME: CredentialField = CredentialField {
    input: "api_key_name",
    column: "api_token",
    rule: CredentialRule::CoinbaseKeyName,
};
const PRIVATE_KEY: CredentialField = CredentialField {
    input: "private_key",
    column: "api_secret",
    rule: CredentialRule::Min(40),
};
const FLEX_TOKEN: CredentialField = CredentialField {
    input: "token",
    column: "api_token",
    rule: CredentialRule::Min(10),
};
const FLEX_QUERY_ID: CredentialField = CredentialField {
    input: "query_id",
    column: "api_secret",
    rule: CredentialRule::Min(3),
};

/// A bank on the curated beta list. `None` as the name means every bank of the provider, and as the
/// countries every country.
struct BetaBank {
    provider: BankingProvider,
    name: Option<&'static str>,
    countries: Option<&'static [&'static str]>,
}

const fn beta(
    provider: BankingProvider,
    name: Option<&'static str>,
    countries: Option<&'static [&'static str]>,
) -> BetaBank {
    BetaBank {
        provider,
        name,
        countries,
    }
}

const BETA_BANKS: [BetaBank; 7] = [
    beta(BankingProvider::EnableBanking, Some("Trade Republic"), None),
    beta(BankingProvider::EnableBanking, Some("MyInvestor Banco"), Some(&["ES"])),
    beta(BankingProvider::EnableBanking, Some("American Express"), Some(&["FR"])),
    beta(BankingProvider::EnableBanking, Some("Banco Cetelem"), Some(&["ES"])),
    beta(BankingProvider::EnableBanking, Some("Banco Mediolanum"), Some(&["ES"])),
    beta(BankingProvider::EnableBanking, Some("DKB"), Some(&["DE"])),
    beta(BankingProvider::Kraken, None, None),
];

impl BankingProvider {
    pub const ALL: [Self; 8] = [
        Self::IndexaCapital,
        Self::Binance,
        Self::Bitpanda,
        Self::Kraken,
        Self::Coinbase,
        Self::InteractiveBrokers,
        Self::Wise,
        Self::EnableBanking,
    ];

    /// The provider's name as a person reads it, for log lines and error messages.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::IndexaCapital => "Indexa Capital",
            Self::Binance => "Binance",
            Self::Bitpanda => "Bitpanda",
            Self::Kraken => "Kraken",
            Self::Coinbase => "Coinbase",
            Self::InteractiveBrokers => "Interactive Brokers",
            Self::Wise => "Wise",
            Self::EnableBanking => "Enable Banking",
        }
    }

    /// The plan feature a connection through this provider needs: a latam subscriber keeps the
    /// direct integrations but not the bank aggregator.
    #[must_use]
    pub const fn plan_feature(self) -> PlanFeature {
        match self {
            Self::EnableBanking => PlanFeature::BankAggregator,
            _ => PlanFeature::DirectIntegrations,
        }
    }

    /// Whether the provider authenticates with user-supplied API keys rather than Enable
    /// Banking's hosted consent flow.
    #[must_use]
    pub const fn uses_api_key(self) -> bool {
        !matches!(self, Self::EnableBanking)
    }

    /// Whether the provider allows only so many fetches made without the user, and takes their PSU
    /// headers to tell the others. Only then does a rate-limit backoff not hold for a sync the user's
    /// visit starts: any other provider has one allowance for both.
    #[must_use]
    pub const fn meters_background_access(self) -> bool {
        matches!(self, Self::EnableBanking)
    }

    /// What the transactions a sync brings are stored under; `None` for a provider that only gives
    /// balances.
    #[must_use]
    pub const fn transaction_source(self) -> Option<TransactionSource> {
        match self {
            Self::EnableBanking => Some(TransactionSource::EnableBanking),
            Self::Wise => Some(TransactionSource::Wise),
            _ => None,
        }
    }

    /// What the user does to bring back a connection through this provider when it needs them.
    #[must_use]
    pub const fn user_action(self) -> BankingConnectionUserAction {
        if self.uses_api_key() {
            BankingConnectionUserAction::UpdateCredentials
        } else {
            BankingConnectionUserAction::Reconnect
        }
    }

    /// Whether a bank is on our curated beta list.
    #[must_use]
    pub fn is_beta_bank(self, aspsp_name: &str, country: Option<&str>) -> bool {
        BETA_BANKS.iter().any(|bank| {
            bank.provider == self
                && bank.name.is_none_or(|name| name == aspsp_name)
                && bank
                    .countries
                    .is_none_or(|countries| country.is_some_and(|country| countries.contains(&country)))
        })
    }

    /// The account type this provider's pending accounts default to.
    #[must_use]
    pub const fn default_account_type(self) -> AccountType {
        match self {
            Self::Wise | Self::EnableBanking => AccountType::Checking,
            _ => AccountType::Investment,
        }
    }

    /// The credentials this provider collects; empty for Enable Banking, which needs none.
    #[must_use]
    pub const fn credential_fields(self) -> &'static [CredentialField] {
        match self {
            Self::IndexaCapital | Self::Wise => &[API_TOKEN],
            Self::Binance | Self::Kraken => &[API_KEY, API_SECRET],
            Self::Bitpanda => &[API_KEY],
            Self::Coinbase => &[API_KEY_NAME, PRIVATE_KEY],
            Self::InteractiveBrokers => &[FLEX_TOKEN, FLEX_QUERY_ID],
            Self::EnableBanking => &[],
        }
    }

    /// The validated request input mapped onto the encrypted connection columns, as
    /// `(column, value)` pairs in the order the provider declares them.
    #[must_use]
    pub fn credential_columns<'a>(
        self,
        input: &'a std::collections::HashMap<&str, String>,
    ) -> Vec<(&'static str, &'a str)> {
        self.credential_fields()
            .iter()
            .filter_map(|field| Some((field.column, input.get(field.input)?.as_str())))
            .collect()
    }
}
