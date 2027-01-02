mod account;
mod account_balance;
mod account_import_config;
mod achievement;
mod ai_consent;
mod api_request;
mod automation_rule;
mod bank;
mod banking_connection;
mod banking_sync_log;
mod budget;
mod budget_period;
mod budget_transaction;
mod category;
mod category_correction;
pub mod concerns;
mod credit_card_detail;
mod dashboard;
mod dashboard_widget;
mod exchange_rate;
mod failed_invoice;
mod forecast_account_setting;
mod forecast_alert;
mod forecast_dismissal;
mod forecast_estimate_adjustment;
mod forecast_excluded_transaction;
mod forecast_item;
mod forecast_item_override;
mod forecast_item_version;
mod forecast_match;
mod forecast_recurring_charge;
mod forecast_recurring_drop;
mod forecast_recurring_kind;
mod forecast_recurring_link;
mod forecast_recurring_view;
mod forecast_review_completion;
mod forecast_snapshot;
mod import;
mod integration_request;
mod label;
mod loan_detail;
mod mcp_tool_call;
mod monthly_summary;
mod newsletter;
pub mod newsletter_recipient;
mod personal_access_token;
mod real_estate_detail;
mod rule_suggestion;
mod saved_filter;
mod savings_goal;
mod savings_goal_period;
mod space;
mod space_invitation;
mod stuck_cohort_snapshot;
pub mod subscription;
mod suppressed_email_address;
mod survey_response;
mod transaction;
mod user;
mod user_active_day;
mod user_lead;
mod user_mail_log;
mod user_setting;
mod widget_definition;
mod widget_revision;

pub use account::{Account, AccountFactory, AccountPolicy};
pub use account_balance::{AccountBalance, AccountBalanceFactory};
pub use account_import_config::{AccountImportConfig, AccountImportConfigFactory};
pub use achievement::{Achievement, AchievementFactory};
pub use ai_consent::{AiConsent, AiConsentFactory};
pub use api_request::{ApiRequest, ApiRequestFactory};
pub use automation_rule::{AutomationRule, AutomationRuleFactory, AutomationRulePolicy};
pub use bank::{Bank, BankFactory};
pub use banking_connection::{
    ABANDONED_RECONNECT_GRACE_MINUTES, BankingConnection, BankingConnectionFactory, ConnectionHealth,
    EXPIRY_WARNING_DAYS, MAX_SCHEDULED_RETRIES, ProviderSession, ProviderSessionAccess,
};
pub use banking_sync_log::BankingSyncLog;
pub use budget::{Budget, BudgetFactory, BudgetPolicy};
pub use budget_period::{BudgetPeriod, BudgetPeriodFactory};
pub use budget_transaction::{BudgetTransaction, BudgetTransactionFactory};
pub use category::{Category, CategoryFactory, CategoryPolicy, Misplacement};
pub use category_correction::{CategoryCorrection, CategoryCorrectionFactory};
pub use credit_card_detail::{CreditCardDetail, CreditCardDetailFactory};
pub use dashboard::{Dashboard, DashboardFactory, DashboardPolicy};
pub use dashboard_widget::{DashboardWidget, DashboardWidgetFactory};
pub use exchange_rate::{ExchangeRate, ExchangeRateFactory};
pub use failed_invoice::{FailedInvoice, FailedInvoiceFactory};
pub use forecast_account_setting::{
    ForecastAccountSetting, ForecastAccountSettingFactory, ForecastAccountSettingPolicy,
};
pub use forecast_alert::{ForecastAlert, ForecastAlertFactory, ForecastAlertPolicy};
pub use forecast_dismissal::{ForecastDismissal, ForecastDismissalFactory, ForecastDismissalPolicy};
pub use forecast_estimate_adjustment::{
    ForecastEstimateAdjustment, ForecastEstimateAdjustmentFactory, ForecastEstimateAdjustmentPolicy,
};
pub use forecast_excluded_transaction::{
    ForecastExcludedTransaction, ForecastExcludedTransactionFactory, ForecastExcludedTransactionPolicy,
};
pub use forecast_item::{ForecastItem, ForecastItemFactory, ForecastItemPolicy};
pub use forecast_item_override::{ForecastItemOverride, ForecastItemOverrideFactory, ForecastItemOverridePolicy};
pub use forecast_item_version::{ForecastItemVersion, ForecastItemVersionFactory, ForecastItemVersionPolicy};
pub use forecast_match::{ForecastMatch, ForecastMatchFactory, ForecastMatchPolicy};
pub use forecast_recurring_charge::ForecastRecurringCharge;
pub use forecast_recurring_drop::{ForecastRecurringDrop, ForecastRecurringDropFactory};
pub use forecast_recurring_kind::ForecastRecurringKind;
pub use forecast_recurring_link::ForecastRecurringLink;
pub use forecast_recurring_view::{ForecastRecurringView, ForecastRecurringViewFactory};
pub use forecast_review_completion::{ForecastReviewCompletion, ForecastReviewCompletionFactory};
pub use forecast_snapshot::{ForecastSnapshot, ForecastSnapshotFactory, ForecastSnapshotPolicy};
pub use import::{Import, ImportChunk, ImportFactory, ImportPolicy};
pub use integration_request::{
    IntegrationRequest, IntegrationRequestFactory, IntegrationRequestVote, IntegrationRequestVoteFactory,
};
pub use label::{Label, LabelFactory, LabelPolicy};
pub use loan_detail::{LoanDetail, LoanDetailFactory};
pub use mcp_tool_call::{McpToolCall, McpToolCallFactory};
pub use monthly_summary::{MonthlySummary, MonthlySummaryFactory, figure};
pub use newsletter::{Newsletter, NewsletterFactory, NewsletterTexts};
pub use newsletter_recipient::{NewsletterRecipient, NewsletterRecipientFactory};
pub use personal_access_token::{PersonalAccessToken, USER_MORPH_CLASS};
pub use real_estate_detail::{RealEstateDetail, RealEstateDetailFactory, RealEstateDetailPolicy};
pub use rule_suggestion::{RuleSuggestion, RuleSuggestionFactory, SuggestionRun, SuggestionRunFactory};
pub use saved_filter::{SavedFilter, SavedFilterFactory};
pub use savings_goal::{PaceStatus, Projection, SavingsGoal, SavingsGoalFactory, SavingsGoalPolicy};
pub use savings_goal_period::{SavingsGoalPeriod, SavingsGoalPeriodFactory};
pub use space::{OWNER_ROLE, Space, SpaceFactory, SpaceMembership};
pub use space_invitation::{SpaceInvitation, SpaceInvitationFactory};
pub use stuck_cohort_snapshot::StuckCohortSnapshot;
pub use subscription::{Subscription, SubscriptionItem};
pub use suppressed_email_address::{SuppressedEmailAddress, SuppressedEmailAddressFactory};
pub use survey_response::{
    CancellationSurveyResponse, CancellationSurveyResponseFactory, FreePlanSurveyResponse,
    FreePlanSurveyResponseFactory,
};
pub use transaction::{CategoryProvenance, Transaction, TransactionFactory, TransactionPolicy};
pub use user::{DEFAULT_LOCALE, User, UserFactory, provision_personal_space};
pub use user_active_day::UserActiveDay;
pub use user_lead::{UserLead, UserLeadFactory};
pub use user_mail_log::{UserMailLog, UserMailLogFactory};
pub use user_setting::{UserSetting, UserSettingFactory};
pub use widget_definition::{WidgetDefinition, WidgetDefinitionFactory, WidgetDefinitionPolicy};
pub use widget_revision::{WidgetRevision, WidgetRevisionFactory};

/// Serializes a date as Laravel serializes a model's dates: ISO 8601 in UTC with microseconds,
/// such as `2026-12-09T10:00:00.000000Z`. For `#[serde(serialize_with = "model_date::serialize")]` on an
/// `Option<Timestamp>`.
pub(crate) mod model_date {
    use laravel::time::Timestamp;
    use serde::Serializer;

    pub fn format(timestamp: Timestamp) -> String {
        timestamp.strftime("%Y-%m-%dT%H:%M:%S%.6fZ").to_string()
    }

    /// A timestamp in UTC, the app's timezone, with its offset written out:
    /// `2026-12-09T10:00:00+00:00`. A model's own dates serialize as [`format`] writes them
    /// instead.
    pub fn iso8601(timestamp: Timestamp) -> String {
        timestamp.strftime("%Y-%m-%dT%H:%M:%S+00:00").to_string()
    }

    #[allow(clippy::ref_option, reason = "serde's `with` passes the field by reference")]
    pub fn serialize<S: Serializer>(timestamp: &Option<Timestamp>, serializer: S) -> Result<S::Ok, S::Error> {
        match timestamp {
            Some(timestamp) => serializer.serialize_str(&format(*timestamp)),
            None => serializer.serialize_none(),
        }
    }

    /// A timestamp column that serializes as the database holds it: `2026-12-09 10:00:00`, in UTC
    /// as the app's connection stores it.
    #[allow(clippy::ref_option, reason = "serde's `with` passes the field by reference")]
    pub fn serialize_raw<S: Serializer>(timestamp: &Option<Timestamp>, serializer: S) -> Result<S::Ok, S::Error> {
        match timestamp {
            Some(timestamp) => serializer.serialize_str(&timestamp.strftime("%Y-%m-%d %H:%M:%S").to_string()),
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

/// Serializes a decimal as a string with exactly `PLACES` decimal places, such as `"3.500"`. For
/// `#[serde(serialize_with = "decimal_text::serialize::<3, _>")]` on a `Decimal`, or
/// `decimal_text::serialize_option` on an `Option<Decimal>`.
pub(crate) mod decimal_text {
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

/// Serializes a JSON column with every empty object, at any depth, as `[]`: clients have always
/// received it that way. For `#[serde(serialize_with = "array_json::serialize")]`
/// on a `serde_json::Value`, or `array_json::serialize_option` on an `Option<serde_json::Value>`.
pub(crate) mod array_json {
    use serde::Serializer;
    use serde_json::Value;

    pub fn as_decoded_array(value: &Value) -> Value {
        match value {
            Value::Object(object) if object.is_empty() => Value::Array(Vec::new()),
            Value::Object(object) => Value::Object(
                object
                    .iter()
                    .map(|(key, value)| (key.clone(), as_decoded_array(value)))
                    .collect(),
            ),
            Value::Array(items) => Value::Array(items.iter().map(as_decoded_array).collect()),
            scalar => scalar.clone(),
        }
    }

    pub fn serialize<S: Serializer>(value: &Value, serializer: S) -> Result<S::Ok, S::Error> {
        serde::Serialize::serialize(&as_decoded_array(value), serializer)
    }

    #[allow(clippy::ref_option, reason = "serde's `with` passes the field by reference")]
    pub fn serialize_option<S: Serializer>(value: &Option<Value>, serializer: S) -> Result<S::Ok, S::Error> {
        match value {
            Some(value) => serialize(value, serializer),
            None => serializer.serialize_none(),
        }
    }
}

/// Serializes a decimal column as a JSON number, such as `0.85`. For
/// `#[serde(serialize_with = "decimal_number::serialize")]` on a `Decimal`, or
/// `decimal_number::serialize_option` on an `Option<Decimal>`.
pub(crate) mod decimal_number {
    use laravel::numeric::Decimal;
    use serde::ser::Error;
    use serde::{Serialize, Serializer};

    use crate::support::money::json_float;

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

    /// A share in percent, written as `json_encode` writes a float: `50.0` goes out as `50`.
    #[allow(clippy::ref_option, reason = "serde's `with` passes the field by reference")]
    pub fn serialize_share<S: Serializer>(share: &Option<Decimal>, serializer: S) -> Result<S::Ok, S::Error> {
        match share.as_ref().and_then(Decimal::to_f64) {
            Some(share) => json_float(share).serialize(serializer),
            None => serializer.serialize_none(),
        }
    }
}

/// A made-up charge key in the shape of a real one: 40 lowercase hex digits.
pub(crate) fn fake_charge_key(fake: &mut laravel::model::Faker) -> String {
    format!("{}{}", fake.uuid().simple(), fake.uuid().simple())[..40].to_owned()
}
