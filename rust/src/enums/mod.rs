//! Ports of the PHP app's `app/Enums`, stored and serialized with the same backing values.

mod account_type;
mod automation;
mod banking;
mod category;
mod chart_color_scheme;
mod import_config_type;
mod property_type;
mod statement_frequency;
mod transaction_source;
mod widget;

pub use account_type::AccountType;
pub use automation::{RuleOrigin, RuleSuggestionStatus, SuggestionRunStatus};
pub use banking::{BankingConnectionStatus, BankingProvider, BankingSyncLogStatus, CredentialField};
pub use category::{CategoryCashflowDirection, CategorySource, CategoryType};
pub use chart_color_scheme::ChartColorScheme;
pub use import_config_type::ImportConfigType;
pub use property_type::PropertyType;
pub use statement_frequency::StatementFrequency;
pub use transaction_source::{AnalysisMode, LabelSource, TransactionSource};
pub use widget::{SystemWidget, WidgetFrame, WidgetHeight, WidgetOrigin, WidgetWidth};
