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

/// Every banking connection of the user, in the table's order.
pub async fn banking_connections(user_id: Uuid) -> laravel::Result<Vec<BankingConnection>> {
    db::table("banking_connections")
        .select(["id", "aspsp_name", "provider", "status"])
        .filter(col("user_id").eq(user_id))
        .get()
        .await
}
