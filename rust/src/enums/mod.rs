//! The app's enums. Where one is stored or sent, its serialized value is what the rows and the
//! clients already hold: renaming it breaks them.

mod access_token_type;
mod account_type;
mod api_credential;
mod api_token_expiry;
mod automation;
mod banking;
mod budget;
mod card;
mod category;
mod chart_color_scheme;
mod drip_email_type;
mod dunning_step;
mod exit_survey;
mod forecast;
mod import;
mod import_config_type;
mod integration_request_status;
mod monthly_summary_card;
mod newsletter;
mod oauth_approval_refusal;
mod oauth_scope;
mod plan_feature;
mod property_type;
mod quick_expense;
mod savings_goal;
mod statement_frequency;
mod suppression_reason;
mod transaction_source;
mod widget;

pub use access_token_type::AccessTokenType;
pub use account_type::AccountType;
pub use api_credential::ApiCredential;
pub use api_token_expiry::ApiTokenExpiry;
pub use automation::{RuleOrigin, RuleSuggestionStatus, SuggestionRunStatus};
pub use banking::{
    BankingConnectionActionReason, BankingConnectionStatus, BankingConnectionUserAction, BankingProvider,
    BankingSyncLogStatus, BankingSyncTrigger, CredentialField, CredentialRule,
};
pub use budget::{BudgetExpenseType, BudgetNotificationType, BudgetPeriodType, CashflowBlock, RolloverType};
pub use card::{CardFormat, CardTheme};
pub use category::{CategoryCashflowDirection, CategoryDeletionStrategy, CategorySource, CategoryType, PALETTE};
pub use chart_color_scheme::ChartColorScheme;
pub use drip_email_type::DripEmailType;
pub use dunning_step::DunningStep;
pub use exit_survey::{
    CancellationOffer, CancellationOutcome, CancellationReason, FreePlanSurveyReason, PaywallGate, UpsellSource,
};
pub use forecast::{
    ForecastAlertLevel, ForecastConfidence, ForecastEstimateBasis, ForecastEstimateKind, ForecastExclusionReason,
    ForecastFrequency, ForecastItemKind, ForecastItemSource, ForecastMatchedBy, ForecastSpikeAnswer,
    ForecastSuggestionKind, RecurringChargeKind, RecurringChargeKindSource, RecurringLinkSource, RecurringLinkStatus,
};
pub use import::{
    ImportAccountAction, ImportAiStatus, ImportCategoryAction, ImportChunkKind, ImportMode, ImportSource, ImportStage,
    ImportStatus,
};
pub use import_config_type::{BrokerImportKind, ImportConfigType};
pub use integration_request_status::IntegrationRequestStatus;
pub use monthly_summary_card::MonthlySummaryCard;
pub use newsletter::{NewsletterRecipientStatus, NewsletterStatus};
pub use oauth_approval_refusal::OAuthApprovalRefusal;
pub use oauth_scope::OAuthScope;
pub use plan_feature::PlanFeature;
pub use property_type::PropertyType;
pub use quick_expense::QuickExpense;
pub use savings_goal::{MonthlyTargetType, SavingsGoalKind, SavingsGoalMonthStatus};
pub use statement_frequency::StatementFrequency;
pub use suppression_reason::SuppressionReason;
pub use transaction_source::{AnalysisMode, LabelSource, TransactionSource};
pub use widget::{SystemWidget, WidgetFrame, WidgetHeight, WidgetOrigin, WidgetWidth};
