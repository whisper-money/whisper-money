//! `App\Jobs\SendUpdateEmailJob`: one update email to one reader, which `email:update` queues for
//! each user of its audience.

use laravel::mail;
use laravel::model::create;
use laravel::queue::{Queueable, job};
use serde::Serialize;

use crate::enums::DripEmailType;
use crate::mail::updates::UpdateEmail;
use crate::models::{User, UserMailLog};
use crate::parity::PortOf;
use crate::queue::EMAILS;

/// Sends the view `view_name` to `user`, once per `email_identifier`: unless they can't receive
/// emails, already got this one, or, for a campaign (`marketing`), turned "Product news and
/// offers" off. A notice goes out whatever that switch says.
// @parity job:App\Jobs\SendUpdateEmailJob
#[derive(Queueable, Serialize)]
pub struct SendUpdateEmailJob {
    pub user: User,
    #[serde(rename = "viewName")]
    pub view_name: String,
    #[serde(rename = "emailIdentifier")]
    pub email_identifier: String,
    pub subject: String,
    pub marketing: bool,
}

#[job(
    queue = "emails",
    tries = 5,
    backoff = [2.seconds(), 5.seconds(), 10.seconds(), 30.seconds()],
    fail_when_missing_models
)]
impl SendUpdateEmailJob {
    async fn handle(self) -> laravel::Result<()> {
        let mut user = self.user.clone();
        user.load(User::setting).await?;

        if !user.can_receive_emails().await? || self.already_sent().await? {
            return Ok(());
        }
        if self.marketing && !user.wants_marketing_emails() {
            return Ok(());
        }

        let mail = UpdateEmail::new(
            user.clone(),
            self.view_name.clone(),
            self.subject.clone(),
            self.marketing,
        )
        .await?;
        mail::to((user.email.as_str(), user.name.as_str()))
            .queue(mail)
            .on_queue(EMAILS)
            .await?;

        create!(UserMailLog {
            user_id: user.id,
            email_type: DripEmailType::Update,
            email_identifier: self.email_identifier.clone(),
            sent_at: laravel::now().timestamp(),
        })
        .await?;

        Ok(())
    }
}

impl SendUpdateEmailJob {
    async fn already_sent(&self) -> laravel::Result<bool> {
        UserMailLog::query()
            .filter(
                UserMailLog::user_id.eq(self.user.id)
                    & UserMailLog::email_type.eq(DripEmailType::Update)
                    & UserMailLog::email_identifier.eq(self.email_identifier.as_str()),
            )
            .exists()
            .await
    }
}

impl PortOf for SendUpdateEmailJob {
    const STORED_CLASS: &'static str = "App\\Jobs\\SendUpdateEmailJob";
}
