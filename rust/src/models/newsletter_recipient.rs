//! `App\Models\NewsletterRecipient`: one reader's copy of a newsletter. The row is written when
//! the newsletter is fanned out, and the unique (newsletter, user) pair keeps a reader from ever
//! getting the same newsletter twice. `ses_message_id` is what SES's bounce and complaint
//! notifications carry in `mail.messageId`; the tracking columns are filled by the tracking side.

use laravel::db::{self, Condition, col};
use laravel::model::{BelongsTo, Faker, IntoCreate, create, factory, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;

use crate::enums::NewsletterRecipientStatus;
use crate::models::{Newsletter, User, model_date};
use crate::support::dates::now_seconds;

const TABLE: &str = "newsletter_recipients";

#[model]
pub struct NewsletterRecipient {
    pub id: Uuid,
    pub newsletter_id: Uuid,
    pub user_id: Uuid,
    pub locale: String,
    pub status: NewsletterRecipientStatus,
    pub ses_message_id: Option<String>,
    #[serde(serialize_with = "model_date::serialize")]
    pub sent_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub opened_at: Option<Timestamp>,
    pub open_count: u32,
    #[serde(serialize_with = "model_date::serialize")]
    pub bounced_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub unsubscribed_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub created_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub updated_at: Option<Timestamp>,

    #[belongs_to]
    pub newsletter: BelongsTo<Newsletter>,
    /// Deleted readers included, as `withTrashed()` reads them.
    #[belongs_to]
    pub user: BelongsTo<User>,
}

/// `Database\Factories\NewsletterRecipientFactory`: an English copy, queued, of a newsletter
/// being sent.
#[factory(NewsletterRecipient)]
pub struct NewsletterRecipientFactory;

impl NewsletterRecipientFactory {
    fn definition(_: &mut Faker) -> impl IntoCreate<NewsletterRecipient> {
        create!(NewsletterRecipient {
            newsletter: Newsletter::factory().sending(),
            user: User::factory(),
            locale: "en",
            status: NewsletterRecipientStatus::Queued,
            open_count: 0_u32,
        })
    }

    #[must_use]
    pub fn sent(self) -> Self {
        self.state(|recipient, _| {
            recipient
                .status(NewsletterRecipientStatus::Sent)
                .sent_at(laravel::now().timestamp())
                .ses_message_id(laravel::str::uuid().to_string())
        })
    }

    #[must_use]
    pub fn skipped(self) -> Self {
        self.state(|recipient, _| recipient.status(NewsletterRecipientStatus::Skipped))
    }

    #[must_use]
    pub fn failed(self) -> Self {
        self.state(|recipient, _| recipient.status(NewsletterRecipientStatus::Failed))
    }
}

/// `recordOpen()`: a load of the open pixel. The first sets `opened_at`, every one counts; one
/// UPDATE, which is also the lookup, so an unknown id costs nothing more.
///
/// # Errors
///
/// Fails when the database does.
pub async fn record_open(recipient: &str) -> laravel::Result<()> {
    let now = now_seconds()?;
    db::table(TABLE)
        .filter(col("id").eq(recipient))
        .update(
            db::Values::new()
                .set("open_count", db::raw!("open_count + 1"))
                .set("opened_at", db::raw!("COALESCE(opened_at, {now})")),
        )
        .await?;

    Ok(())
}

/// `recordBounce()`: SES reported a permanent bounce for this message. Any email that isn't a
/// newsletter copy matches no row.
///
/// # Errors
///
/// Fails when the database does.
pub async fn record_bounce(ses_message_id: &str) -> laravel::Result<()> {
    stamp_once("bounced_at", col("ses_message_id").eq(ses_message_id)).await
}

/// `recordUnsubscribe()`: the reader switched product news off from this copy's link. The row
/// must be theirs, and only the first unsubscribe counts.
///
/// # Errors
///
/// Fails when the database does.
pub async fn record_unsubscribe(recipient: &str, user: Uuid) -> laravel::Result<()> {
    stamp_once("unsubscribed_at", col("id").eq(recipient) & col("user_id").eq(user)).await
}

/// Sets `column` to now on the rows `matching` picks that don't have it yet, in whole seconds as
/// Eloquent writes it: MySQL would round a fraction up to the next second.
async fn stamp_once(column: &str, matching: Condition) -> laravel::Result<()> {
    let now = now_seconds()?;
    db::table(TABLE)
        .filter(matching & col(column).is_null())
        .update(db::Values::new().set(column, now).set("updated_at", now))
        .await?;

    Ok(())
}
