//! `App\Http\Controllers\Api\ImportDataController`: what the import drawers read before a file
//! goes in.

use laravel::prelude::*;
use serde_json::{Value, json};

use crate::config::ai_import_mapping::AiImportMapping;
use crate::http::middleware::shared_collections::{
    listed_automation_rules, listed_banks, listed_categories, listed_labels,
};
use crate::models::concerns::SoftDeletes;
use crate::models::{Account, User};

/// The user's accounts with their banks, categories, own banks, labels and automation rules.
// @parity route:GET /api/import/data
pub async fn index(Authenticated(user): Authenticated<User>) -> laravel::Result<Json<Value>> {
    let accounts = Account::query()
        .filter(Account::user_id.eq(user.id) & Account::not_deleted())
        .with(Account::bank)
        .order_by(Account::name)
        .get()
        .await?;

    Ok(Json(json!({
        "accounts": accounts,
        "categories": listed_categories(user.id).await?,
        "banks": listed_banks(user.id).await?,
        "labels": listed_labels(user.id).await?,
        "automationRules": listed_automation_rules(user.id).await?,
    })))
}

/// `ImportColumnSuggestionController`: the AI's guess at which column of a file holds what. A user
/// `AiImportMappingGate` turns away is refused before the body is read.
///
/// Partial: the suggester (`ImportColumnSuggester`, its validation, cache and failure reports) comes
/// with the AI port (TODO(D5)). Until then a user the gate lets through gets PHP's answer when no
/// suggestion could be made, which the wizard reads as "map the columns by hand".
// @parity route:POST /api/import/column-suggestions partial
// @parity form-request:App\Http\Requests\Api\SuggestImportColumnsRequest partial
pub async fn column_suggestions(Authenticated(user): Authenticated<User>) -> laravel::Result<Json<Value>> {
    let config = AiImportMapping::current().await?;
    let allowed =
        config.enabled && config.typesafe_enabled && (config.free_users_enabled || user.has_pro_plan().await?);
    if !allowed {
        return Err(laravel::abort_with(403, "This action is unauthorized."));
    }

    Ok(Json(json!({ "data": null, "cached": false })))
}
