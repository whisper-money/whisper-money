//! `ImportHistoryPresenter`: what the wizard reads about a user's imports, the state of one
//! import and the context it starts from.
//!
//! Partial: `history()` and the undo summary, which the Settings page reads, come with it (D1b).

use std::collections::HashMap;

use laravel::db::{self, FromRow};
use laravel::str::Uuid;
use serde_json::{Value, json};

use crate::actions::default_categories::default_categories;
use crate::enums::{CategoryType, ImportSource};
use crate::http::handlers::translate;
use crate::models::concerns::{Archivable, BelongsToSpace, SoftDeletes};
use crate::models::{Account, Category, Import, User, php_date, php_json};
use crate::services::imports::accounts;

/// The state of one import, as the wizard polls it. What failed stays in the database; the user
/// gets a sentence, never an exception.
#[must_use]
pub fn status(import: &Import) -> Value {
    let mut stats = import.stats.clone().unwrap_or_else(|| json!([]));
    if let Some(undo) = stats.get_mut("undo").and_then(Value::as_object_mut) {
        undo.remove("error");
    }
    let date = |timestamp: Option<laravel::time::Timestamp>| timestamp.map(php_date::iso8601);

    json!({
        "id": import.id,
        "source": import.source,
        "mode": import.mode,
        "status": import.status,
        "file_name": import.file_name,
        "stats": php_json::as_php_array(&stats),
        "error": import.error.as_ref().map(|_| translate("The import stopped before it finished.")),
        "created_at": date(import.created_at),
        "finished_at": date(import.finished_at),
        "undone_at": date(import.undone_at),
    })
}

/// What the wizard needs before it reads the file: the space's accounts, its categories, whether
/// the AI picks up what stays uncategorized, and the column layout each source was last imported
/// with.
///
/// Partial: `aiAvailable` is `false` until `AiCategorizationGate` is ported (TODO(D5)), as PHP
/// answers for a user the gate turns away.
pub async fn context(user: &mut User) -> laravel::Result<Value> {
    let space_id = user.active_space().await?.id;
    let categories = Category::query()
        .filter(Category::user_id.eq(user.id) & Category::for_space(space_id) & Category::not_deleted())
        .order_by(Category::name)
        .get()
        .await?;
    let running = Import::query()
        .filter(Import::user_id.eq(user.id) & Import::running())
        .value(Import::id)
        .await?;
    let mappable_ids = Account::query()
        .filter(accounts::mappable(user.id, Some(space_id)))
        .pluck(Account::id)
        .await?;

    Ok(json!({
        "inOnboarding": !user.is_onboarded(),
        "aiAvailable": false,
        "running": running,
        "accounts": space_accounts(user, space_id).await?,
        "mappableAccountIds": mappable_ids,
        "categories": categories,
        "defaultCategoryNames": default_category_names(),
        "transferTargets": {
            "own": transfer_target(user, &categories, "Own account"),
            "ignored": transfer_target(user, &categories, "Other transfers"),
        },
        "profiles": profiles(user).await?,
    }))
}

/// Every seeded category under both of its names, so a Spanish file's "Seguros" finds a category
/// seeded in English as "Insurance".
fn default_category_names() -> Vec<Value> {
    default_categories("en")
        .iter()
        .zip(default_categories("es"))
        .map(|(en, es)| json!({ "en": en.name, "es": es.name }))
        .collect()
}

/// Where a kind of transfer goes by default: the seeded transfer category of that name when the
/// user still has it, in either language, or the one to create in its place, in their own.
fn transfer_target(user: &User, categories: &[Category], canonical: &str) -> Value {
    let position = default_categories("en")
        .iter()
        .position(|seeded| seeded.name == canonical);
    let seeded = position.map(|index| &default_categories("en")[index]);
    let localized = |locale: &str| {
        position.map_or_else(
            || canonical.to_owned(),
            |index| default_categories(locale)[index].name.clone(),
        )
    };
    let names = [canonical.to_lowercase(), localized("es").to_lowercase()];
    let existing = categories
        .iter()
        .find(|category| category.r#type == CategoryType::Transfer && names.contains(&category.name.to_lowercase()));

    json!({
        "category_id": existing.map(|category| category.id),
        "name": if user.preferred_locale() == "es" { localized("es") } else { canonical.to_owned() },
        "icon": seeded.map_or("ArrowLeftRight", |seeded| seeded.icon.as_str()),
        "color": seeded.map_or("stone", |seeded| seeded.color.as_str()),
    })
}

async fn space_accounts(user: &User, space_id: Uuid) -> laravel::Result<Vec<Value>> {
    let accounts = Account::query()
        .filter(Account::user_id.eq(user.id) & Account::for_space(space_id) & Account::not_deleted())
        .with(Account::bank)
        .order_by(Account::name)
        .get()
        .await?;

    let counts = transaction_counts(&accounts.iter().map(|account| account.id).collect::<Vec<_>>()).await?;
    let mut listed = Vec::with_capacity(accounts.len());
    for account in accounts {
        let transactions = counts.get(&account.id).copied().unwrap_or(0);
        let bank = account
            .bank
            .as_ref()
            .map(|bank| json!({ "id": bank.id, "name": bank.name, "logo": bank.logo }));
        listed.push(json!({
            "id": account.id,
            "name": account.name,
            "type": account.r#type,
            "currency_code": account.currency_code,
            "connected": account.is_connected(),
            "archived": account.is_archived(),
            "transactions_count": transactions,
            "bank": bank,
        }));
    }

    Ok(listed)
}

#[derive(FromRow)]
struct TransactionCount {
    account_id: Uuid,
    total: i64,
}

/// `withCount('transactions')`: each account's live movements, in one query.
async fn transaction_counts(account_ids: &[Uuid]) -> laravel::Result<HashMap<Uuid, i64>> {
    let rows = db::table("transactions")
        .filter(db::col("account_id").is_in(account_ids.to_vec()) & db::col("deleted_at").is_null())
        .select(("account_id", db::raw!("count(*)").alias("total")))
        .group_by(["account_id"])
        .get::<TransactionCount>()
        .await?;

    Ok(rows.into_iter().map(|row| (row.account_id, row.total)).collect())
}

/// The layout each source was last imported with, so the second file from the same app isn't
/// mapped by hand again.
async fn profiles(user: &User) -> laravel::Result<Value> {
    let mut profiles = serde_json::Map::new();
    for source in ImportSource::ALL {
        let options = Import::query()
            .filter(Import::user_id.eq(user.id) & Import::source.eq(source) & Import::options.is_not_null())
            .order_by(Import::created_at.desc())
            .value(Import::options)
            .await?
            .flatten();
        let profile = options
            .and_then(|options| options.get("profile").cloned())
            .unwrap_or(Value::Null);
        profiles.insert(source.value().to_owned(), profile);
    }

    Ok(Value::Object(profiles))
}
