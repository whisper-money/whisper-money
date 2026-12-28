//! The rows the admin pages list: `App\Support\Admin\AdminUserRow` and
//! `AdminIntegrationRequestRow`.

use laravel::db::{self, Builder, FromRow, col};
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::{Serialize, Serializer};
use serde_json::{Value, json};

use crate::models::User;
use crate::models::model_date::iso8601;

/// A user as the admin pages list them.
pub fn user_row(user: &User) -> Value {
    json!({
        "id": user.id,
        "name": user.name,
        "email": user.email,
        "locale": user.locale,
        "currency_code": user.currency_code,
        "created_at": user.created_at.map(iso8601),
        "last_active_at": user.last_active_at.map(iso8601),
    })
}

/// An integration request with its vote count, its distinct voters (one user may vote more than
/// once, so `voters_count` can be lower) and its author's email.
#[derive(FromRow, Serialize)]
pub struct IntegrationRequestRow {
    id: Uuid,
    name: String,
    url: String,
    status: String,
    comment: Option<String>,
    votes_count: i64,
    voters_count: i64,
    submitted_by: Option<String>,
    #[serde(serialize_with = "iso8601_or_null")]
    created_at: Option<Timestamp>,
}

/// `toIso8601String()`, as the rows write their dates, not the model's `.000000Z`.
#[allow(clippy::ref_option, reason = "serde's `with` passes the field by reference")]
fn iso8601_or_null<S: Serializer>(timestamp: &Option<Timestamp>, serializer: S) -> Result<S::Ok, S::Error> {
    timestamp.map(iso8601).serialize(serializer)
}

/// Requests with their counts, most voted first and the newest first among equals. A table query
/// with subqueries rather than the model's `user` relation, which leaves deleted users out: an
/// author who deleted their account still signs their requests here, as `withTrashed()` does.
pub fn integration_request_rows() -> Builder {
    db::table("integration_requests")
        .select((
            "id",
            "name",
            "url",
            "status",
            "comment",
            "created_at",
            db::raw!(
                "(select count(*) from integration_request_votes \
                 where integration_request_votes.integration_request_id = integration_requests.id)"
            )
            .alias("votes_count"),
            db::raw!(
                "(select count(distinct user_id) from integration_request_votes \
                 where integration_request_votes.integration_request_id = integration_requests.id)"
            )
            .alias("voters_count"),
            db::raw!("(select email from users where users.id = integration_requests.user_id)").alias("submitted_by"),
        ))
        .order_by(col("votes_count").desc())
        .order_by(col("created_at").desc())
}
