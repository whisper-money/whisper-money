mod account;
mod account_balance;
mod account_import_config;
mod automation_rule;
mod bank;
mod banking_connection;
mod banking_sync_log;
mod category;
mod category_correction;
pub mod concerns;
mod credit_card_detail;
mod exchange_rate;
mod label;
mod loan_detail;
mod real_estate_detail;
mod rule_suggestion;
mod saved_filter;
mod space;
mod space_invitation;
mod transaction;
mod user;
mod user_setting;

pub use account::{Account, AccountFactory};
pub use account_balance::{AccountBalance, AccountBalanceFactory};
pub use account_import_config::{AccountImportConfig, AccountImportConfigFactory};
pub use automation_rule::{AutomationRule, AutomationRuleFactory};
pub use bank::{Bank, BankFactory};
pub use banking_connection::{BankingConnection, BankingConnectionFactory, ProviderSession, ProviderSessionAccess};
pub use banking_sync_log::BankingSyncLog;
pub use category::{Category, CategoryFactory};
pub use category_correction::{CategoryCorrection, CategoryCorrectionFactory};
pub use credit_card_detail::{CreditCardDetail, CreditCardDetailFactory};
pub use exchange_rate::{ExchangeRate, ExchangeRateFactory};
pub use label::{Label, LabelFactory};
pub use loan_detail::{LoanDetail, LoanDetailFactory};
pub use real_estate_detail::{RealEstateDetail, RealEstateDetailFactory};
pub use rule_suggestion::{RuleSuggestion, RuleSuggestionFactory, SuggestionRun, SuggestionRunFactory};
pub use saved_filter::{SavedFilter, SavedFilterFactory};
pub use space::{OWNER_ROLE, Space, SpaceFactory, SpaceMembership};
pub use space_invitation::{SpaceInvitation, SpaceInvitationFactory};
pub use transaction::{Transaction, TransactionFactory};
pub use user::{DEFAULT_LOCALE, User, UserFactory, provision_personal_space};
pub use user_setting::{UserSetting, UserSettingFactory};

/// Serializes a date as Laravel serializes a model's dates: ISO 8601 in UTC with microseconds,
/// such as `2026-12-09T10:00:00.000000Z`. For `#[serde(serialize_with = "php_date::serialize")]` on an
/// `Option<Timestamp>`.
pub(crate) mod php_date {
    use laravel::time::Timestamp;
    use serde::Serializer;

    pub fn format(timestamp: Timestamp) -> String {
        timestamp.strftime("%Y-%m-%dT%H:%M:%S%.6fZ").to_string()
    }

    #[allow(clippy::ref_option, reason = "serde's `with` passes the field by reference")]
    pub fn serialize<S: Serializer>(timestamp: &Option<Timestamp>, serializer: S) -> Result<S::Ok, S::Error> {
        match timestamp {
            Some(timestamp) => serializer.serialize_str(&format(*timestamp)),
            None => serializer.serialize_none(),
        }
    }

    pub fn serialize_required<S: Serializer>(timestamp: &Timestamp, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&format(*timestamp))
    }

    /// A day under the plain `date` cast, which Laravel serializes as the start of that day in UTC:
    /// `2026-12-09T00:00:00.000000Z`. (A `date:Y-m-d` cast serializes as the bare day, as a
    /// `civil::Date` already does.)
    pub fn serialize_day<S: Serializer>(day: &laravel::time::civil::Date, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&day.strftime("%Y-%m-%dT00:00:00.000000Z").to_string())
    }
}

/// Serializes a decimal as Laravel's `decimal:<places>` cast does: a string with exactly that
/// many places, such as `"3.500"`. For `#[serde(serialize_with = "php_decimal::serialize::<3, _>")]`
/// on a `Decimal`, or `php_decimal::serialize_option` on an `Option<Decimal>`.
pub(crate) mod php_decimal {
    use laravel::numeric::Decimal;
    use serde::Serializer;

    pub fn serialize<const PLACES: i64, S: Serializer>(value: &Decimal, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(&value.round(PLACES).with_scale(PLACES))
    }

    #[allow(clippy::ref_option, reason = "serde's `with` passes the field by reference")]
    pub fn serialize_option<const PLACES: i64, S: Serializer>(
        value: &Option<Decimal>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        match value {
            Some(value) => serialize::<PLACES, S>(value, serializer),
            None => serializer.serialize_none(),
        }
    }
}

/// Serializes a decimal column under Laravel's `float` cast: a JSON number, such as `0.85`. For
/// `#[serde(serialize_with = "php_float::serialize")]` on a `Decimal`, or
/// `php_float::serialize_option` on an `Option<Decimal>`.
pub(crate) mod php_float {
    use laravel::numeric::Decimal;
    use serde::Serializer;
    use serde::ser::Error;

    pub fn serialize<S: Serializer>(value: &Decimal, serializer: S) -> Result<S::Ok, S::Error> {
        let float = value
            .to_f64()
            .ok_or_else(|| S::Error::custom("a decimal column out of a float's range"))?;
        serializer.serialize_f64(float)
    }

    #[allow(clippy::ref_option, reason = "serde's `with` passes the field by reference")]
    pub fn serialize_option<S: Serializer>(value: &Option<Decimal>, serializer: S) -> Result<S::Ok, S::Error> {
        match value {
            Some(value) => serialize(value, serializer),
            None => serializer.serialize_none(),
        }
    }
}
