//! The newsletter's two jobs: the fan-out, and one send per reader's copy.

use laravel::queue::{IntoMiddleware, Queueable, job};
use laravel::str::Uuid;
use serde::Serialize;

use crate::enums::NewsletterRecipientStatus;
use crate::mail::NewsletterMail;
use crate::models::{Newsletter, NewsletterRecipient, User};
use crate::parity::PortOf;
use crate::services::newsletters;
use crate::support::dates::now_seconds;

/// Writes a newsletter's copies and queues a send for each (`App\Jobs\DispatchNewsletterJob`).
// @parity job:App\Jobs\DispatchNewsletterJob
#[derive(Queueable, Serialize)]
pub struct DispatchNewsletterJob {
    pub newsletter: Newsletter,
}

#[job(tries = 3, backoff = [10.seconds(), 60.seconds()], timeout = 600.seconds())]
impl DispatchNewsletterJob {
    async fn handle(self) -> laravel::Result<()> {
        newsletters::dispatch(self.newsletter.id).await
    }

    async fn failed(self, error: &laravel::Error) -> laravel::Result<()> {
        tracing::error!(newsletter_id = %self.newsletter.id, exception = %error, "Newsletter fan-out failed");

        Ok(())
    }
}

impl PortOf for DispatchNewsletterJob {
    const STORED_CLASS: &'static str = "App\\Jobs\\DispatchNewsletterJob";
}

/// Sends one reader's copy (`App\Jobs\SendNewsletterJob`). It claims the row first, so a copy whose
/// earlier run died mid-send (left in `sending`) is never sent twice; a reader who opted out,
/// bounced or left since the fan-out is skipped. The provider's message id is kept for SES's bounce
/// notifications. Retried for a day while the rate limit holds it back, failing after three errors.
// @parity job:App\Jobs\SendNewsletterJob
#[derive(Queueable, Serialize)]
pub struct SendNewsletterJob {
    #[serde(rename = "recipientId")]
    pub recipient_id: Uuid,
}

#[job(
    queue = "emails",
    retry_for = 24.hours(),
    max_errors = 3,
    backoff = [5.seconds(), 30.seconds(), 120.seconds()]
)]
impl SendNewsletterJob {
    fn middleware(&self) -> impl IntoMiddleware {
        crate::queue::middleware::rate_limited_emails()
    }

    async fn handle(self) -> laravel::Result<()> {
        if !self.claim().await? {
            return Ok(());
        }
        let Some(recipient) = NewsletterRecipient::query()
            .filter(NewsletterRecipient::id.eq(self.recipient_id))
            .with(NewsletterRecipient::newsletter)
            .with(NewsletterRecipient::user)
            .first()
            .await?
        else {
            // `findOrFail()`: the row went between the claim and here, so the retries end in `failed()`.
            return Err(laravel::Error::msg(format!(
                "No newsletter recipient {}.",
                self.recipient_id
            )));
        };
        // Deleted readers too, as PHP's `withTrashed()`: they are skipped below.
        let (Some(newsletter), Some(user)) = (recipient.newsletter.try_loaded(), recipient.user.try_loaded()) else {
            return self.set_status(NewsletterRecipientStatus::Skipped).await;
        };
        let (newsletter, mut user): (Newsletter, User) = (newsletter.clone(), user.clone());
        user.load(User::setting).await?;

        if !user.can_receive_emails().await? || !user.wants_marketing_emails() {
            return self.set_status(NewsletterRecipientStatus::Skipped).await;
        }

        let mail = NewsletterMail::new(newsletter, &recipient.locale, Some(user.clone()), Some(recipient.id));
        let sent = match laravel::mail::to((user.email.as_str(), user.name.as_str()))
            .send(mail)
            .await
        {
            Ok(sent) => sent,
            Err(error) => {
                // Nothing went out, so the retry may claim the row again. The send error is the one
                // worth reporting, whatever happens to that.
                if let Err(requeue) = self.set_status(NewsletterRecipientStatus::Queued).await {
                    tracing::error!(newsletter_recipient_id = %self.recipient_id, error = %requeue, "Could not put the copy back in the queue");
                }
                return Err(error);
            }
        };

        let now = now_seconds()?;
        NewsletterRecipient::query()
            .filter(NewsletterRecipient::id.eq(self.recipient_id))
            .update()
            .status(NewsletterRecipientStatus::Sent)
            .sent_at(Some(now))
            .ses_message_id(sent.id().map(str::to_owned))
            .updated_at(Some(now))
            .await?;

        Ok(())
    }

    async fn failed(self, error: &laravel::Error) -> laravel::Result<()> {
        self.give_up(Some(error)).await
    }
}

impl SendNewsletterJob {
    /// What the job does once out of retries (`failed()`): the copy is marked failed, unless it
    /// went out meanwhile.
    ///
    /// # Errors
    ///
    /// Fails when the database does.
    pub async fn give_up(&self, error: Option<&laravel::Error>) -> laravel::Result<()> {
        tracing::warn!(
            newsletter_recipient_id = %self.recipient_id,
            exception = error.map(ToString::to_string),
            "Newsletter copy failed after its retries"
        );

        NewsletterRecipient::query()
            .filter(
                NewsletterRecipient::id.eq(self.recipient_id)
                    & NewsletterRecipient::status
                        .is_in([NewsletterRecipientStatus::Queued, NewsletterRecipientStatus::Sending]),
            )
            .update()
            .status(NewsletterRecipientStatus::Failed)
            .updated_at(Some(now_seconds()?))
            .await?;

        Ok(())
    }

    /// Moves the copy from `queued` to `sending`: `false` when it is no longer queued, or gone.
    async fn claim(&self) -> laravel::Result<bool> {
        let claimed = NewsletterRecipient::query()
            .filter(
                NewsletterRecipient::id.eq(self.recipient_id)
                    & NewsletterRecipient::status.eq(NewsletterRecipientStatus::Queued),
            )
            .update()
            .status(NewsletterRecipientStatus::Sending)
            .updated_at(Some(now_seconds()?))
            .await?;

        Ok(claimed == 1)
    }

    async fn set_status(&self, status: NewsletterRecipientStatus) -> laravel::Result<()> {
        NewsletterRecipient::query()
            .filter(NewsletterRecipient::id.eq(self.recipient_id))
            .update()
            .status(status)
            .updated_at(Some(now_seconds()?))
            .await?;

        Ok(())
    }
}

impl PortOf for SendNewsletterJob {
    const STORED_CLASS: &'static str = "App\\Jobs\\SendNewsletterJob";
}
