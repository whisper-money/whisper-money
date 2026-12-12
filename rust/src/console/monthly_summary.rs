//! `App\Console\Commands\SendMonthlySummariesCommand` and `PreviewMonthlySummaryCommand`.

mod preview;

pub use preview::preview_monthly_summary;

use laravel::console::{Console, command};
use laravel::model::Relation;
use laravel::str::Uuid;
use laravel::time::ToSpan;
use laravel::time::civil::Date;
use laravel::time::tz::TimeZone;

use crate::config::accounts::Accounts;
use crate::config::mail::DripEmails;
use crate::config::monthly_summary::MonthlySummary as Window;
use crate::enums::DripEmailType;
use crate::jobs::drip::{SendMonthlySummaryEmailJob, SendMonthlySummaryReminderEmailJob};
use crate::models::concerns::SoftDeletes;
use crate::models::{User, UserMailLog};
use crate::services::monthly_summary::{readiness, summaries};
use crate::support::dates::{add_months_overflowing, year_month};
use crate::support::timezone;

/// Queue the monthly summary email, and the reminder for users whose month is not ready yet.
///
/// Runs hourly through the window rather than once on a fixed morning: much of the user base is in
/// American timezones, where a Madrid 9am is the middle of the night, and this is the one email
/// whose whole point is that it gets opened. Each pass picks the readers for whom it is now the
/// send hour, locally. The report goes out on the 3rd; a month still moving is retried daily, and
/// on the last day it goes out with whatever is there, saying so.
// @parity command:email:monthly-summary
#[command("email:monthly-summary")]
pub async fn send_monthly_summaries(
    /// Only this user, ignoring the send hour
    #[arg(long)]
    user: Option<String>,
    /// The closed month to report, as YYYY-MM (defaults to last month)
    #[arg(long)]
    month: Option<String>,
    /// Report what would be queued without queueing anything
    #[arg(long)]
    dry_run: bool,
    console: &mut Console,
) -> laravel::Result<()> {
    if !laravel::config().section::<DripEmails>().enabled {
        console.info("Drip emails are disabled. Nothing to do.");
        return Ok(());
    }

    let pass = Pass {
        window: laravel::config().section::<Window>().clone(),
        accounts: Accounts::current().await?,
        only: user,
        month: closed_month(month.as_deref())?,
        dry_run,
    };
    let mut queued = 0;
    for zone in pass.timezones_due_now().await? {
        queued += pass.process_timezone(&zone, console).await?;
    }

    console.info(format!("Queued {queued} monthly summary email(s)."));

    Ok(())
}

/// One run of the command: its options and the window it reads them against.
struct Pass {
    window: Window,
    accounts: Accounts,
    only: Option<String>,
    month: Date,
    dry_run: bool,
}

impl Pass {
    /// The timezones for which it is the send hour, on a day inside the window. Asking each of the
    /// dozen or so stored zones what time it is beats expressing local time in SQL.
    async fn timezones_due_now(&self) -> laravel::Result<Vec<String>> {
        if self.only.is_some() {
            return Ok(vec![self.window.fallback_timezone.clone()]);
        }

        Ok(self
            .known_timezones()
            .await?
            .into_iter()
            .filter(|zone| self.is_due(zone))
            .collect())
    }

    async fn known_timezones(&self) -> laravel::Result<Vec<String>> {
        let mut zones: Vec<String> = User::query()
            .filter(User::timezone.is_not_null())
            .distinct()
            .pluck(User::timezone)
            .await?
            .into_iter()
            .flatten()
            .filter(|zone| timezone::is_canonical_identifier(zone))
            .collect();
        if !zones.contains(&self.window.fallback_timezone) {
            zones.push(self.window.fallback_timezone.clone());
        }

        Ok(zones)
    }

    fn is_due(&self, zone: &str) -> bool {
        let Some(local) = local_now(zone) else {
            return false;
        };

        local.hour() == self.window.send_hour
            && local.day() >= self.window.first_day
            && local.day() <= self.window.last_day
    }

    /// Pages through the zone's candidates by id, as PHP's `chunkById()` does: a page by offset
    /// would skip readers once the queued sends log the ones before them out of the candidates.
    async fn process_timezone(&self, zone: &str, console: &mut Console) -> laravel::Result<usize> {
        // `--user` is a key, as PHP's `whereKey()` reads it: anything else matches nobody.
        let Some(candidates) = self.candidates(zone) else {
            return Ok(0);
        };
        let day = Day {
            of_month: local_now(zone).map(|local| local.day()),
        };
        let mut queued = 0;
        let mut after: Option<Uuid> = None;
        loop {
            let mut page = candidates.clone();
            if let Some(after) = after {
                page &= User::id.gt(after);
            }
            let users = User::query()
                .filter(page)
                .with(User::setting)
                .order_by(User::id)
                .limit(PAGE)
                .get()
                .await?;
            let Some(last) = users.last().map(|user| user.id) else {
                break;
            };
            let full = users.len() == usize::try_from(PAGE).unwrap_or(usize::MAX);
            for mut user in users {
                if self.process(&mut user, day, console).await? {
                    queued += 1;
                }
            }
            if !full {
                break;
            }
            after = Some(last);
        }

        Ok(queued)
    }

    /// The onboarded readers of `zone` (the fallback zone takes those with none) who haven't had
    /// this month's report in any space yet.
    fn candidates(&self, zone: &str) -> Option<laravel::db::Condition> {
        let mut candidates = User::not_deleted()
            & User::excluding_shared_accounts(&self.accounts)
            & User::onboarded_at.is_not_null()
            & !User::mail_logs.exists_where(
                UserMailLog::email_type.eq(DripEmailType::MonthlySummary)
                    & UserMailLog::email_identifier.like(format!("{}:%", year_month(self.month))),
            );
        candidates &= match &self.only {
            Some(only) => match only.parse::<Uuid>() {
                Ok(id) => User::id.eq(id),
                Err(_) => return None,
            },
            None if zone == self.window.fallback_timezone => User::timezone.eq(zone) | User::timezone.is_null(),
            None => User::timezone.eq(zone),
        };

        Some(candidates)
    }

    /// Whether anything was queued for `user`.
    async fn process(&self, user: &mut User, day: Day, console: &mut Console) -> laravel::Result<bool> {
        if !user.wants_monthly_summary_email() {
            return Ok(false);
        }

        if !readiness::has_data_for(user.id, self.month).await? {
            // Nothing dated inside the month: there is no report to write, however many days are
            // left in the window.
            return self.remind(user, day, console).await;
        }
        if readiness::is_ready(user, self.month).await? {
            return self.send(user, true, console).await;
        }
        if self.is_last_day(day) {
            return self.send(user, false, console).await;
        }

        self.remind(user, day, console).await
    }

    async fn send(&self, user: &mut User, complete: bool, console: &mut Console) -> laravel::Result<bool> {
        let Some(summary) = summaries::freeze(user, self.month, complete).await? else {
            return Ok(false);
        };

        if self.dry_run {
            console.line(format!(
                "would send {} — {} ({}){}",
                user.email,
                summary.period,
                summary.card.as_str(),
                if complete { "" } else { ", incomplete" }
            ));
            return Ok(true);
        }

        SendMonthlySummaryEmailJob {
            user: user.clone(),
            summary,
        }
        .dispatch()
        .await?;

        Ok(true)
    }

    /// The nudge goes out on the first day of the window only, and only to someone who was already
    /// using the app. Every later day is a silent retry.
    async fn remind(&self, user: &User, day: Day, console: &mut Console) -> laravel::Result<bool> {
        if !self.is_first_day(day) || !readiness::deserves_reminder(user, self.month).await? {
            return Ok(false);
        }

        if self.dry_run {
            console.line(format!("would remind {} — {}", user.email, year_month(self.month)));
            return Ok(true);
        }

        SendMonthlySummaryReminderEmailJob {
            user: user.clone(),
            period: year_month(self.month),
            deadline: deadline(self.month, self.window.last_day).to_string(),
        }
        .dispatch()
        .await?;

        Ok(true)
    }

    fn is_first_day(&self, day: Day) -> bool {
        self.only.is_some() || day.of_month == Some(self.window.first_day)
    }

    fn is_last_day(&self, day: Day) -> bool {
        self.only.is_none() && day.of_month == Some(self.window.last_day)
    }
}

/// Today in the zone being processed, read once for the whole zone.
#[derive(Clone, Copy)]
struct Day {
    of_month: Option<i8>,
}

const PAGE: u64 = 100;

/// The day the report goes out whatever happens: the window's last day in the month after.
pub(crate) fn deadline(month: Date, last_day: i8) -> Date {
    let next = month.first_of_month().saturating_add(1.month());

    next.saturating_add(i64::from(last_day - 1).days())
}

/// `--month` as the first day of that month, or last month's when it isn't given.
///
/// # Errors
///
/// Fails when `month` isn't `YYYY-MM`.
pub fn closed_month(month: Option<&str>) -> laravel::Result<Date> {
    match month {
        // Carbon's `subMonth()` overflows: on 31 March it lands on 3 March, so the month is March.
        None => Ok(add_months_overflowing(laravel::now().date(), -1).first_of_month()),
        Some(month) => Date::strptime("%Y-%m-%d", format!("{month}-01"))
            .map_err(|_| laravel::Error::msg(format!("The month {month} isn't YYYY-MM."))),
    }
}

fn local_now(zone: &str) -> Option<laravel::time::civil::DateTime> {
    let zone = TimeZone::get(zone).ok()?;

    Some(laravel::now().timestamp().to_zoned_datetime(zone).datetime())
}
