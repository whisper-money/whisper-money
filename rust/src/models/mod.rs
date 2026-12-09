mod user;

pub use user::User;

/// Serializes a date as Laravel serializes a model's dates: ISO 8601 in UTC with microseconds,
/// such as `2026-12-09T10:00:00.000000Z`. For `#[serde(serialize_with = "php_date::serialize")]` on an
/// `Option<Timestamp>`.
pub(crate) mod php_date {
    use laravel::time::Timestamp;
    use serde::Serializer;

    pub fn format(timestamp: Timestamp) -> String {
        timestamp.strftime("%Y-%m-%dT%H:%M:%S%.6fZ").to_string()
    }

    #[allow(clippy::ref_option, reason = "serde's `with` passes the field by reference")]
    pub fn serialize<S: Serializer>(timestamp: &Option<Timestamp>, serializer: S) -> Result<S::Ok, S::Error> {
        match timestamp {
            Some(timestamp) => serializer.serialize_str(&format(*timestamp)),
            None => serializer.serialize_none(),
        }
    }
}
