//! `App\Services\Newsletter\NewsletterService` and `NewsletterAudience`: who a newsletter goes to,
//! its one-way trip from draft to sent, and the fan-out into one queued copy per reader.
//!
//! Every transition is a conditional UPDATE on the status it leaves, so two admins (or the
//! scheduler and an admin) racing on the same newsletter can never both send it.

use laravel::db::{self, Condition, FromRow, col};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::{Timestamp, ToSpan};

use crate::config::accounts::Accounts;
use crate::enums::{NewsletterRecipientStatus, NewsletterStatus};
use crate::jobs::newsletters::{DispatchNewsletterJob, SendNewsletterJob};
use crate::mail::NewsletterMail;
use crate::models::concerns::SoftDeletes;
use crate::models::{Newsletter, NewsletterRecipient, User, UserSetting};
use crate::support::dates::{now_seconds, whole_seconds};
use crate::support::ordered_uuid::ordered_uuid7;

/// Rows written, and copies queued, per round trip.
const CHUNK: u64 = 500;

/// How long a newsletter may sit in `sending` before the scheduler fans it out again.
const STALLED_AFTER_MINUTES: i64 = 60;

/// Who gets product news: everybody but the shared accounts and the app-store reviewer, minus
/// those who switched product news off and the addresses SES told us to stop mailing.
#[must_use]
pub fn audience(accounts: &Accounts) -> Condition {
    User::not_deleted()
        & User::excluding_shared_accounts(accounts)
        & User::email.ne(accounts.review_email.clone())
        & !User::setting.exists_where(UserSetting::notify_marketing.eq(false))
        & Condition::from(db::raw!(
            "not exists (select 1 from suppressed_email_addresses where suppressed_email_addresses.email = LOWER(users.email))"
        ))
}

#[derive(FromRow)]
struct LocaleCount {
    locale: Option<String>,
    aggregate: i64,
}

/// How many readers each version would reach right now (`countByLocale`).
///
/// # Errors
///
/// Fails when the database does.
pub async fn audience_count_by_locale() -> laravel::Result<[(&'static str, i64); 2]> {
    let accounts = Accounts::current().await?;
    let rows = db::table("users")
        .filter(audience(&accounts))
        .select(("users.locale", db::raw!("count(*)").alias("aggregate")))
        .group_by(["users.locale"])
        .get::<LocaleCount>()
        .await?;

    let mut counts = Newsletter::LOCALES.map(|locale| (locale, 0));
    for row in rows {
        let locale = Newsletter::locale_for(row.locale.as_deref());
        if let Some(count) = counts.iter_mut().find(|(key, _)| *key == locale) {
            count.1 += row.aggregate;
        }
    }

    Ok(counts)
}

/// Who a test send goes to: a user, whose name and unsubscribe link it carries, or a bare address.
pub enum TestRecipient {
    User(Box<User>),
    Address(String),
}

/// Sends both versions to `to`, without a recipient row and whatever their marketing setting: an
/// admin checking the copy before it goes out.
///
/// # Errors
///
/// Fails when the mailer does.
pub async fn send_test(newsletter: &Newsletter, to: TestRecipient) -> laravel::Result<()> {
    for locale in Newsletter::LOCALES {
        match &to {
            TestRecipient::User(user) => {
                let mail = NewsletterMail::new(newsletter.clone(), locale, Some(User::clone(user)), None);
                laravel::mail::to((user.email.as_str(), user.name.as_str()))
                    .send(mail)
                    .await?;
            }
            TestRecipient::Address(address) => {
                let mail = NewsletterMail::new(newsletter.clone(), locale, None, None);
                laravel::mail::to(address.as_str()).send(mail).await?;
            }
        }
    }

    Ok(())
}

/// The HTML part `user` would get of the `locale` version: the admin's preview.
///
/// # Errors
///
/// Fails when the unsubscribe link can't be signed.
pub fn render_html(newsletter: &Newsletter, locale: &str, user: Option<User>) -> laravel::Result<String> {
    let email = laravel::mail::render(NewsletterMail::new(newsletter.clone(), locale, user, None))?;

    Ok(email.html().unwrap_or_default().to_owned())
}

/// A draft's content as `newsletters:draft` saves it. A preheader is `None` when the input leaves
/// it out, which an update keeps as it was, and `Some(None)` when the input clears it.
pub struct DraftFields {
    pub subject_es: String,
    pub subject_en: String,
    pub preheader_es: Option<Option<String>>,
    pub preheader_en: Option<Option<String>>,
    pub body_es: String,
    pub body_en: String,
    pub sender: String,
}

/// Creates a draft from `fields`, or, given an `id`, updates that newsletter while it is a draft.
/// `None` when there was no such draft.
///
/// # Errors
///
/// Fails when the database does.
pub async fn save_draft(id: Option<&str>, fields: &DraftFields) -> laravel::Result<Option<Newsletter>> {
    let Some(id) = id else {
        let created = Newsletter::create()
            .subject_es(fields.subject_es.clone())
            .subject_en(fields.subject_en.clone())
            .preheader_es(fields.preheader_es.clone().flatten())
            .preheader_en(fields.preheader_en.clone().flatten())
            .body_es(fields.body_es.clone())
            .body_en(fields.body_en.clone())
            .sender(fields.sender.clone())
            .status(NewsletterStatus::Draft)
            .await?;
        return Ok(Some(created));
    };

    let mut update = Newsletter::query()
        .filter(col("id").eq(id) & Newsletter::status.eq(NewsletterStatus::Draft))
        .update()
        .subject_es(fields.subject_es.clone())
        .subject_en(fields.subject_en.clone())
        .body_es(fields.body_es.clone())
        .body_en(fields.body_en.clone())
        .sender(fields.sender.clone())
        .updated_at(Some(now_seconds()?));
    if let Some(preheader) = &fields.preheader_es {
        update = update.preheader_es(preheader.clone());
    }
    if let Some(preheader) = &fields.preheader_en {
        update = update.preheader_en(preheader.clone());
    }
    if update.await? == 0 {
        return Ok(None);
    }

    Newsletter::query().filter(col("id").eq(id)).first().await
}

/// Sends a draft now.
///
/// # Errors
///
/// Fails when the newsletter isn't a draft, or its fan-out can't be queued.
pub async fn send_now(newsletter: &Newsletter) -> laravel::Result<()> {
    if !claim_for_sending(newsletter, NewsletterStatus::Draft).await? {
        return Err(refusal(NewsletterStatus::Draft, NewsletterStatus::Sending));
    }

    Ok(())
}

/// Sends a scheduled newsletter whose time came; `false` when another run already took it.
///
/// # Errors
///
/// Fails when its fan-out can't be queued.
pub async fn send_scheduled(newsletter: &Newsletter) -> laravel::Result<bool> {
    claim_for_sending(newsletter, NewsletterStatus::Scheduled).await
}

/// Schedules a draft for `at`, which must be in the future.
///
/// # Errors
///
/// Fails when `at` has passed or the newsletter isn't a draft.
pub async fn schedule(newsletter: &Newsletter, at: Timestamp) -> laravel::Result<()> {
    if at <= laravel::now().timestamp() {
        return Err(Refusal::PastTime.into());
    }

    transition_or_fail(
        newsletter,
        NewsletterStatus::Draft,
        NewsletterStatus::Scheduled,
        ScheduledAt::Set(at),
    )
    .await
}

/// Takes a scheduled newsletter back to draft.
///
/// # Errors
///
/// Fails when the newsletter isn't scheduled.
pub async fn unschedule(newsletter: &Newsletter) -> laravel::Result<()> {
    transition_or_fail(
        newsletter,
        NewsletterStatus::Scheduled,
        NewsletterStatus::Draft,
        ScheduledAt::Clear,
    )
    .await
}

/// Fans out again the newsletters left in `sending` for an hour: their fan-out job died. The
/// recipients already written are kept, and only the queued ones get a job again.
///
/// # Errors
///
/// Fails when the database or the queue does.
pub async fn resume_stalled() -> laravel::Result<usize> {
    let stalled_before = laravel::now()
        .timestamp()
        .checked_sub(STALLED_AFTER_MINUTES.minutes())?;
    let stalled = Newsletter::query()
        .filter(Newsletter::status.eq(NewsletterStatus::Sending) & Newsletter::updated_at.le(stalled_before))
        .get()
        .await?;

    for newsletter in &stalled {
        Newsletter::query()
            .filter(Newsletter::id.eq(newsletter.id))
            .update()
            .updated_at(now_seconds()?)
            .await?;
        DispatchNewsletterJob {
            newsletter: newsletter.clone(),
        }
        .dispatch()
        .await?;
    }

    Ok(stalled.len())
}

/// The fan-out: a copy for every reader of the audience, a job per copy still queued, and the
/// newsletter marked sent. Run again on a half-done newsletter, it writes only the missing copies.
///
/// # Errors
///
/// Fails when the database or the queue does.
pub async fn dispatch(newsletter_id: Uuid) -> laravel::Result<()> {
    let Some(newsletter) = Newsletter::find(newsletter_id).await? else {
        return Ok(());
    };
    if newsletter.status != NewsletterStatus::Sending {
        return Ok(());
    }

    create_recipients(&newsletter).await?;

    let queued = NewsletterRecipient::newsletter_id.eq(newsletter.id)
        & NewsletterRecipient::status.eq(NewsletterRecipientStatus::Queued);
    let mut after: Option<Uuid> = None;
    loop {
        let page = after.map_or_else(|| queued.clone(), |id| queued.clone() & NewsletterRecipient::id.gt(id));
        let ids: Vec<Uuid> = NewsletterRecipient::query()
            .filter(page)
            .order_by(NewsletterRecipient::id)
            .limit(CHUNK)
            .pluck(NewsletterRecipient::id)
            .await?;
        let Some(last) = ids.last().copied() else {
            break;
        };
        after = Some(last);

        for recipient_id in ids {
            SendNewsletterJob { recipient_id }.dispatch().await?;
        }
    }

    let now = now_seconds()?;
    Newsletter::query()
        .filter(Newsletter::id.eq(newsletter.id))
        .update()
        .status(NewsletterStatus::Sent)
        .sent_at(Some(now))
        .updated_at(Some(now))
        .await?;

    Ok(())
}

#[derive(FromRow)]
struct AudienceMember {
    id: Uuid,
    locale: Option<String>,
}

/// One queued copy per reader, written in chunks; the unique (newsletter, user) pair skips the
/// readers a previous run already wrote.
async fn create_recipients(newsletter: &Newsletter) -> laravel::Result<()> {
    let accounts = Accounts::current().await?;
    let readers = audience(&accounts);
    let mut after: Option<Uuid> = None;
    loop {
        let page = after.map_or_else(|| readers.clone(), |id| readers.clone() & User::id.gt(id));
        let members = db::table("users")
            .filter(page)
            .select(["users.id", "users.locale"])
            .order_by(col("users.id"))
            .limit(CHUNK)
            .get::<AudienceMember>()
            .await?;
        let Some(last) = members.last() else {
            break;
        };
        after = Some(last.id);

        let now = now_seconds()?;
        let rows: Vec<_> = members
            .iter()
            .map(|member| {
                db::values! {
                    id: ordered_uuid7(),
                    newsletter_id: newsletter.id,
                    user_id: member.id,
                    locale: Newsletter::locale_for(member.locale.as_deref()),
                    status: NewsletterRecipientStatus::Queued.as_str(),
                    open_count: 0,
                    created_at: now,
                    updated_at: now,
                }
            })
            .collect();
        db::table("newsletter_recipients").insert_or_ignore(rows).await?;
    }

    Ok(())
}

/// Moves `from` to `sending` and queues the fan-out, handing the newsletter back to `from` when the
/// job can't be queued.
async fn claim_for_sending(newsletter: &Newsletter, from: NewsletterStatus) -> laravel::Result<bool> {
    if !transition(newsletter, from, NewsletterStatus::Sending, ScheduledAt::Keep).await? {
        return Ok(false);
    }

    let queued = DispatchNewsletterJob {
        newsletter: newsletter.clone(),
    }
    .dispatch()
    .await;
    if let Err(error) = queued {
        transition(newsletter, NewsletterStatus::Sending, from, ScheduledAt::Keep).await?;
        return Err(error);
    }

    Ok(true)
}

/// What a transition does to `scheduled_at`.
enum ScheduledAt {
    Keep,
    Set(Timestamp),
    Clear,
}

/// The conditional UPDATE every transition is: `true` when this call moved the row.
async fn transition(
    newsletter: &Newsletter,
    from: NewsletterStatus,
    to: NewsletterStatus,
    scheduled_at: ScheduledAt,
) -> laravel::Result<bool> {
    let mut update = Newsletter::query()
        .filter(Newsletter::id.eq(newsletter.id) & Newsletter::status.eq(from))
        .update()
        .status(to)
        .updated_at(Some(now_seconds()?));
    match scheduled_at {
        ScheduledAt::Keep => {}
        ScheduledAt::Set(at) => update = update.scheduled_at(Some(whole_seconds(at)?)),
        ScheduledAt::Clear => update = update.scheduled_at(None::<Timestamp>),
    }

    Ok(update.await? == 1)
}

async fn transition_or_fail(
    newsletter: &Newsletter,
    from: NewsletterStatus,
    to: NewsletterStatus,
    scheduled_at: ScheduledAt,
) -> laravel::Result<()> {
    if transition(newsletter, from, to, scheduled_at).await? {
        Ok(())
    } else {
        Err(refusal(from, to))
    }
}

fn refusal(from: NewsletterStatus, to: NewsletterStatus) -> laravel::Error {
    Refusal::WrongStatus { from, to }.into()
}

/// Why the service turned a transition down: PHP's `LogicException` (the newsletter is no longer
/// where the move starts) and `InvalidArgumentException` (a schedule for a time that has passed).
/// The admin pages turn each into its own message.
#[derive(Debug)]
pub enum Refusal {
    WrongStatus {
        from: NewsletterStatus,
        to: NewsletterStatus,
    },
    PastTime,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::WrongStatus { from, to } => {
                write!(
                    formatter,
                    "Only a {} newsletter can become {}.",
                    from.as_str(),
                    to.as_str()
                )
            }
            Self::PastTime => formatter.write_str("A newsletter can only be scheduled for a time in the future."),
        }
    }
}

impl std::error::Error for Refusal {}
