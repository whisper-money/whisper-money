//! `App\\Models\\NewsletterRecipient`'s feedback stamps: a newsletter copy SES bounced, or one the
//! reader unsubscribed from. The model itself comes with the newsletter (E2b).

use laravel::db::{self, Condition, col};
use laravel::str::Uuid;
use laravel::time::Timestamp;

const TABLE: &str = "newsletter_recipients";

/// `NewsletterRecipient::recordBounce()`: SES reported a permanent bounce for this message. Any
/// email that isn't a newsletter copy matches no row.
///
/// # Errors
///
/// Fails when the database does.
pub async fn record_bounce(ses_message_id: &str) -> laravel::Result<()> {
    stamp_once("bounced_at", col("ses_message_id").eq(ses_message_id)).await
}

/// `NewsletterRecipient::recordUnsubscribe()`: the reader switched product news off from this
/// copy's link. The row must be theirs, and only the first unsubscribe counts.
///
/// # Errors
///
/// Fails when the database does.
pub async fn record_unsubscribe(recipient: &str, user: Uuid) -> laravel::Result<()> {
    stamp_once("unsubscribed_at", col("id").eq(recipient) & col("user_id").eq(user)).await
}

/// Sets `column` to now on the rows `matching` picks that don't have it yet. Now in whole seconds,
/// as Eloquent writes it: MySQL would round a fraction up to the next second.
async fn stamp_once(column: &str, matching: Condition) -> laravel::Result<()> {
    let now = Timestamp::from_second(laravel::now().timestamp().as_second())?;
    db::table(TABLE)
        .filter(matching & col(column).is_null())
        .update(db::Values::new().set(column, now).set("updated_at", now))
        .await?;

    Ok(())
}
