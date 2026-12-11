//! The addresses SES told us to stop mailing, from the bounce and complaint feedback SNS posts to
//! `POST /api/ses/feedback`, and the newsletter copies that feedback names.
//!
//! Keyed by the address rather than by the user: bounces also arrive for addresses that were never
//! users, and a reader who fixes a typo in their email starts receiving again on their own.

use laravel::db::{self, col};
use laravel::model::{Faker, IntoCreate, create, factory, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;

use crate::enums::SuppressionReason;
use crate::models::php_date;

/// A row of `suppressed_email_addresses`: `App\Models\SuppressedEmailAddress`.
#[model]
pub struct SuppressedEmailAddress {
    pub id: Uuid,
    pub email: String,
    pub reason: SuppressionReason,
    #[serde(serialize_with = "php_date::serialize_required")]
    pub suppressed_at: Timestamp,
    #[serde(serialize_with = "php_date::serialize")]
    pub created_at: Option<Timestamp>,
    #[serde(serialize_with = "php_date::serialize")]
    pub updated_at: Option<Timestamp>,
}

/// `Database\Factories\SuppressedEmailAddressFactory`: a bounced address.
#[factory(SuppressedEmailAddress)]
pub struct SuppressedEmailAddressFactory;

impl SuppressedEmailAddressFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<SuppressedEmailAddress> {
        create!(SuppressedEmailAddress {
            email: fake.email().to_lowercase(),
            reason: SuppressionReason::Bounce,
            suppressed_at: laravel::now().timestamp(),
        })
    }
}

impl SuppressedEmailAddress {
    /// Records the latest feedback for an address: a second bounce, or a complaint after a
    /// bounce, overwrites the reason and the date, since what the mailbox says now is what matters.
    ///
    /// # Errors
    ///
    /// Fails when the database does.
    pub async fn suppress(email: &str, reason: SuppressionReason) -> laravel::Result<()> {
        let address = normalize(email);
        if address.is_empty() {
            return Ok(());
        }

        Self::update_or_create(
            Self::email.eq(address),
            create!(SuppressedEmailAddress {
                reason,
                suppressed_at: laravel::now().timestamp(),
                ..
            }),
        )
        .await?;

        Ok(())
    }

    /// # Errors
    ///
    /// Fails when the database does.
    pub async fn is_suppressed(email: &str) -> laravel::Result<bool> {
        Self::query().filter(Self::email.eq(normalize(email))).exists().await
    }
}

/// Stored lowercased, so a bounce for `Foo@Example.com` also silences the `foo@example.com` we hold.
fn normalize(email: &str) -> String {
    email.trim().to_lowercase()
}

/// `NewsletterRecipient::recordBounce()`: SES reported a permanent bounce for this message. Any
/// email that isn't a newsletter copy matches no row.
///
/// # Errors
///
/// Fails when the database does.
pub async fn record_newsletter_bounce(ses_message_id: &str) -> laravel::Result<()> {
    let now = laravel::now().timestamp();
    db::table("newsletter_recipients")
        .filter(col("ses_message_id").eq(ses_message_id) & col("bounced_at").is_null())
        .update(db::Values::new().set("bounced_at", now).set("updated_at", now))
        .await?;

    Ok(())
}

/// `NewsletterRecipient::recordUnsubscribe()`: the reader switched product news off from this
/// copy's link. The row must be theirs, and only the first unsubscribe counts.
///
/// # Errors
///
/// Fails when the database does.
pub async fn record_newsletter_unsubscribe(recipient: &str, user: Uuid) -> laravel::Result<()> {
    let now = laravel::now().timestamp();
    db::table("newsletter_recipients")
        .filter(col("id").eq(recipient) & col("user_id").eq(user) & col("unsubscribed_at").is_null())
        .update(db::Values::new().set("unsubscribed_at", now).set("updated_at", now))
        .await?;

    Ok(())
}
