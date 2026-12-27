//! Who the AI may work for: `AiCategorizationGate` and `AiImportMappingGate`.

use crate::config::ai::{AiCategorization, TypeSafe};
use crate::config::ai_import_mapping::AiImportMapping;
use crate::models::User;

/// `AiCategorizationGate::allows()`: no transaction is sent to the model unless the kill switch is
/// on, the user is on the paid plan and consents to the current copy.
///
/// # Errors
///
/// Fails when the subscription or the consents can't be read.
pub async fn categorization_allows(user: &User) -> laravel::Result<bool> {
    Ok(AiCategorization::enabled().await? && user.has_pro_plan().await? && user.has_active_ai_consent().await?)
}

/// `AiImportMappingGate::allows()`: the kill switch, a TypeSafe AI key and either a paid plan or free
/// users let in. No consent: only a file's column headers and shapes are sent.
///
/// # Errors
///
/// Fails when the subscription can't be read.
pub async fn import_mapping_allows(user: &User) -> laravel::Result<bool> {
    let config = AiImportMapping::current().await?;

    Ok(config.enabled && TypeSafe::enabled().await? && (config.free_users_enabled || user.has_pro_plan().await?))
}
