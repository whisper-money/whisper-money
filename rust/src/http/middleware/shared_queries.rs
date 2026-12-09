//! The reads the shared Inertia props need from tables Rust has no models for yet, kept apart so
//! the tasks that port those models can swap each query for its model.

use laravel::db::{self, col};
use laravel::str::Uuid;
use serde::Serialize;

/// The chart preferences of a `user_settings` row.
#[derive(db::FromRow)]
pub struct ChartSettings {
    pub chart_color_scheme: String,
    pub include_loans_in_net_worth_chart: bool,
    pub include_real_estate_in_net_worth_chart: bool,
}

/// A banking connection as the frontend's `bankingConnections` lists it.
#[derive(db::FromRow, Serialize)]
pub struct BankingConnection {
    pub id: Uuid,
    pub aspsp_name: String,
    pub provider: String,
    pub status: String,
}

/// The user's chart preferences, or `None` when they have no settings row yet.
pub async fn chart_settings(user_id: Uuid) -> laravel::Result<Option<ChartSettings>> {
    db::table("user_settings")
        .select([
            "chart_color_scheme",
            "include_loans_in_net_worth_chart",
            "include_real_estate_in_net_worth_chart",
        ])
        .filter(col("user_id").eq(user_id))
        .first()
        .await
}

/// Every banking connection of the user that isn't deleted, in the table's order.
pub async fn banking_connections(user_id: Uuid) -> laravel::Result<Vec<BankingConnection>> {
    db::table("banking_connections")
        .select(["id", "aspsp_name", "provider", "status"])
        .filter(col("user_id").eq(user_id) & col("deleted_at").is_null())
        .get()
        .await
}

/// How far back the share of hand-entered transactions is measured (`User::MANUAL_ENTRY_WINDOW_DAYS`).
const MANUAL_ENTRY_WINDOW_DAYS: i64 = 30;

/// The account types without a transaction ledger (`AccountType::hasTransactionLedger`).
const ACCOUNTS_WITHOUT_LEDGER: [&str; 4] = ["investment", "loan", "retirement", "real_estate"];

/// Whether at least a quarter of the transactions the user added in the last 30 days were typed by
/// hand: `User::addsTransactionsByHand`.
pub async fn adds_transactions_by_hand(user_id: Uuid) -> laravel::Result<bool> {
    let recent = || {
        db::table("transactions").filter(
            col("user_id").eq(user_id)
                & col("deleted_at").is_null()
                & col("created_at").ge(laravel::now().timestamp()
                    - laravel::time::SignedDuration::from_hours(24 * MANUAL_ENTRY_WINDOW_DAYS)),
        )
    };
    let total = recent().count().await?;
    let manual = recent().filter(col("source").eq("manually_created")).count().await?;

    Ok(total > 0 && manual * 4 >= total)
}

/// Whether the user has an open account that keeps a transaction ledger.
pub async fn has_ledger_account(user_id: Uuid) -> laravel::Result<bool> {
    db::table("accounts")
        .filter(
            col("user_id").eq(user_id)
                & col("deleted_at").is_null()
                & col("archived_at").is_null()
                & col("type").is_not_in(ACCOUNTS_WITHOUT_LEDGER),
        )
        .exists()
        .await
}
