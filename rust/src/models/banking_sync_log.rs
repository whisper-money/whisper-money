use laravel::model::{BelongsTo, model};
use laravel::time::Timestamp;

use crate::enums::BankingSyncLogStatus;
use crate::models::{BankingConnection, model_date};

/// A row of `banking_sync_logs`: how one sync attempt of a connection ended. It has no
/// `updated_at`: a log line is written once.
#[model]
pub struct BankingSyncLog {
    pub id: u64,
    pub banking_connection_id: laravel::str::Uuid,
    pub status: BankingSyncLogStatus,
    #[default]
    pub attempt: u8,
    pub error_message: Option<String>,
    pub error_class: Option<String>,
    pub duration_ms: Option<u32>,
    pub metadata: Option<serde_json::Value>,
    #[serde(serialize_with = "model_date::serialize_required")]
    pub created_at: Timestamp,

    #[belongs_to]
    pub banking_connection: BelongsTo<BankingConnection>,
}
