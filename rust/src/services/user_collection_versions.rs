//! `App\Services\UserCollectionVersions`: a short fingerprint of each list the app shell shares
//! with every page, so the client keeps the lists between visits and learns the moment one changes.
//!
//! Each fingerprint folds the row count (trashed rows included) and the latest `updated_at` of every
//! table the serialized list reads from: a create, an edit, a soft delete, a restore or a hard delete
//! each move one of the two, whoever made it. A rule's labels live on a pivot, which touches the rule.
//!
//! The fingerprints are PHP's to the byte (same inputs, same xxh3), so a client that loaded a page
//! from either backend keeps its cached lists on the other.

use std::collections::HashMap;

use laravel::db::{self, FromRow};
use laravel::str::Uuid;

/// The fingerprint of each shared list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CollectionVersions {
    pub accounts: String,
    pub categories: String,
    pub banks: String,
    pub labels: String,
    pub automation_rules: String,
}

#[derive(FromRow)]
struct SourceVersion {
    source: String,
    row_count: i64,
    updated: Option<String>,
}

impl CollectionVersions {
    /// Every table a shared list is read from, scoped to the user, in one query. Accounts carry their
    /// bank, which may be a shared one, and a property the loan it is linked to.
    ///
    /// `updated_at` is written as PDO hands it to PHP: PHP's connection keeps the server's default
    /// time zone, while this one runs in UTC, so the latest write is read back in the server's zone.
    ///
    /// # Errors
    ///
    /// Fails when the query fails.
    pub async fn of(user_id: Uuid) -> laravel::Result<Self> {
        let rows: Vec<SourceVersion> = db::query!(
            "SELECT 'accounts' AS source, COUNT(*) AS row_count, DATE_FORMAT(CONVERT_TZ(MAX(updated_at), @@session.time_zone, @@global.time_zone), '%Y-%m-%d %H:%i:%s') AS updated
               FROM accounts WHERE user_id = {user_id}
             UNION ALL SELECT 'account_banks', COUNT(*), DATE_FORMAT(CONVERT_TZ(MAX(updated_at), @@session.time_zone, @@global.time_zone), '%Y-%m-%d %H:%i:%s')
               FROM banks WHERE id IN (SELECT bank_id FROM accounts WHERE user_id = {user_id})
             UNION ALL SELECT 'real_estate_details', COUNT(*), DATE_FORMAT(CONVERT_TZ(MAX(updated_at), @@session.time_zone, @@global.time_zone), '%Y-%m-%d %H:%i:%s')
               FROM real_estate_details WHERE account_id IN (SELECT id FROM accounts WHERE user_id = {user_id})
             UNION ALL SELECT 'categories', COUNT(*), DATE_FORMAT(CONVERT_TZ(MAX(updated_at), @@session.time_zone, @@global.time_zone), '%Y-%m-%d %H:%i:%s')
               FROM categories WHERE user_id = {user_id}
             UNION ALL SELECT 'banks', COUNT(*), DATE_FORMAT(CONVERT_TZ(MAX(updated_at), @@session.time_zone, @@global.time_zone), '%Y-%m-%d %H:%i:%s')
               FROM banks WHERE user_id = {user_id}
             UNION ALL SELECT 'labels', COUNT(*), DATE_FORMAT(CONVERT_TZ(MAX(updated_at), @@session.time_zone, @@global.time_zone), '%Y-%m-%d %H:%i:%s')
               FROM labels WHERE user_id = {user_id}
             UNION ALL SELECT 'automation_rules', COUNT(*), DATE_FORMAT(CONVERT_TZ(MAX(updated_at), @@session.time_zone, @@global.time_zone), '%Y-%m-%d %H:%i:%s')
               FROM automation_rules WHERE user_id = {user_id}"
        )
        .select_as()
        .await?;

        let sources: HashMap<String, String> = rows
            .into_iter()
            .map(|row| {
                (
                    row.source,
                    format!("{}@{}", row.row_count, row.updated.unwrap_or_default()),
                )
            })
            .collect();
        let fingerprint = |names: &[&str]| {
            let folded = names
                .iter()
                .map(|name| sources.get(*name).map_or("0@", String::as_str))
                .collect::<Vec<_>>()
                .join("|");

            xxh3(folded.as_bytes())
        };

        Ok(Self {
            accounts: fingerprint(&["accounts", "account_banks", "real_estate_details"]),
            categories: fingerprint(&["categories"]),
            banks: fingerprint(&["banks"]),
            labels: fingerprint(&["labels"]),
            automation_rules: fingerprint(&["automation_rules", "categories", "labels"]),
        })
    }
}

/// PHP's `hash('xxh3', …)`: the canonical, big-endian hex digest.
fn xxh3(bytes: &[u8]) -> String {
    format!("{:016x}", twox_hash::XxHash3_64::oneshot(bytes))
}

#[cfg(test)]
mod tests {
    use super::xxh3;

    /// Digests from `php -r "echo hash('xxh3', '…');"`.
    #[test]
    fn hashes_to_the_known_value() {
        assert_eq!(xxh3(b"0@|0@|0@"), "3fcaf69e7d04d8bc");
        assert_eq!(xxh3(b"3@2026-12-11 10:00:00|1@|0@"), "ac11c14be51d7fa8");
    }
}
