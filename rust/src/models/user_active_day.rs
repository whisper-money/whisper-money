use laravel::db::{self, values};
use laravel::model::{BelongsTo, model};
use laravel::str::Uuid;
use laravel::time::civil::Date;
use laravel::time::tz;

use crate::models::{User, model_date};

/// A row of `user_active_days`: a UTC day a user opened the app, one row per user and day. The
/// table's key is the pair; `user_id` stands in as the model's key, so don't find or update a day
/// by it.
#[model]
pub struct UserActiveDay {
    #[key]
    pub user_id: Uuid,
    #[serde(serialize_with = "model_date::serialize_day")]
    pub date: Date,

    #[belongs_to]
    pub user: BelongsTo<User>,
}

impl UserActiveDay {
    /// Records that `user` is active today, in UTC, once: `record`.
    ///
    /// # Errors
    ///
    /// Fails when the row can't be written.
    pub async fn record(user: &User) -> laravel::Result<()> {
        let today = laravel::now().with_time_zone(tz::TimeZone::UTC).date();
        db::table("user_active_days")
            .insert_or_ignore([values! { user_id: user.id, date: today }])
            .await?;

        Ok(())
    }
}
