//! `banking:health`: how every Enable Banking bank is doing, in one table, and an email for the ones
//! that are broken for everybody.
//!
//! There are two ways a bank fails, and an operator command to tell its users about each: an
//! authorization that never completes (`banking:notify-connect-failure`) and connections that used to
//! work and stopped (`banking:notify-outage`). Which bank is in which state is decided by those
//! commands' own conditions, in [`crate::services::banking::failures`], so the table can't claim
//! something different from the notice it tells the operator to send.
//!
//! Every column but one is a snapshot of right now. The last one is measured over `banking_sync_logs`,
//! so an outage is still legible once it is over.

use std::collections::HashSet;
use std::time::Duration;

use indexmap::IndexMap;
use laravel::console::{Console, command};
use laravel::db::{self, FromRow, col};
use laravel::mail;
use laravel::str::Uuid;
use laravel::time::{Timestamp, ToSpan};

use super::console_output;
use crate::config::mail::ReportRecipients;
use crate::enums::{BankingConnectionStatus, BankingSyncLogStatus};
use crate::mail::bank_health::{BankHealthAlertEmail, BrokenBank};
use crate::models::model_date;
use crate::rules::cast_to_int;
use crate::services::banking::failures::{
    MIN_AFFECTED_USERS, bank_identifier, explained_by_an_outage, failed_authorizations, through_enable_banking,
};
use crate::support::cache_store::SerializedValues;
use crate::support::dates::diff_for_humans;

/// How many runs must have failed before a drought counts as the bank's, rather than as a single bad
/// cycle. The scheduler syncs every six hours, so four is a full day of them.
const MIN_FAILED_RUNS: i64 = 4;

/// Report how every Enable Banking bank is doing, and alert on the ones that are broken for everyone
// @parity command:banking:health
#[command("banking:health")]
pub async fn report_bank_health(
    /// Also email the owners about the banks that are broken for everyone
    #[arg(long)]
    email: bool,
    /// Days before the same bank can be alerted about again
    #[arg(long, default_value = "7")]
    repeat_after: String,
    /// Hours without a successful sync before a live connection counts as failing
    #[arg(long, default_value = "48")]
    stale_hours: String,
    /// Days of sync history to measure each bank's success rate over
    #[arg(long, default_value = "7")]
    history_days: String,
    console: &mut Console,
) -> laravel::Result<u8> {
    let window = Window::starting_now(at_least_one(&stale_hours), at_least_one(&history_days));
    let banks = collect_banks(&window).await?;
    if banks.is_empty() {
        console_output::info(console, "No Enable Banking connection on record.");
        return Ok(0);
    }
    render_report(console, &banks, &window);
    if !email {
        return Ok(0);
    }

    send_alert(console, &banks, &window, at_least_one(&repeat_after)).await
}

fn at_least_one(option: &str) -> i64 {
    cast_to_int(option).max(1)
}

/// The moments a run measures against.
struct Window {
    now: Timestamp,
    /// A live connection whose last sync is older than this counts as failing.
    stale_before: Timestamp,
    history_days: i64,
}

impl Window {
    fn starting_now(stale_hours: i64, history_days: i64) -> Self {
        let now = laravel::now().timestamp();

        Self {
            now,
            stale_before: hours_before(now, stale_hours),
            history_days,
        }
    }

    fn ago(&self, moment: Timestamp) -> String {
        diff_for_humans(moment, self.now)
    }
}

/// A century at most, so an absurd option reads as "always" instead of leaving the calendar.
fn hours_before(moment: Timestamp, hours: i64) -> Timestamp {
    moment - hours.min(100 * 365 * 24).hours()
}

/// One bank with both funnels: how its authorizations went, and how the connections still being
/// retried are doing.
#[derive(Debug)]
struct BankHealth {
    key: String,
    name: String,
    country: String,
    attempts: i64,
    users: i64,
    sessions: i64,
    failed_authorizations: i64,
    affected_users: i64,
    sync: SyncHealth,
    history: SyncHistory,
}

/// The connections the scheduler is still retrying, as they stand right now.
#[derive(Debug, Default)]
struct SyncHealth {
    live: usize,
    live_users: usize,
    /// Throttled by the provider rather than failed by the bank.
    rate_limited: usize,
    /// The rest: those that should be syncing.
    syncing: usize,
    failing: usize,
    failing_users: usize,
    newest_sync: Option<Timestamp>,
    /// Apart from the one above on purpose: a throttled connection syncing an hour ago says nothing
    /// about the ones that are down.
    newest_failing_sync: Option<Timestamp>,
}

/// How the bank's syncs have gone over the window, from the row the job writes on every run.
#[derive(Debug, Default)]
struct SyncHistory {
    runs: i64,
    succeeded_runs: i64,
    last_success_at: Option<Timestamp>,
}

impl SyncHistory {
    const fn failed_runs(&self) -> i64 {
        self.runs - self.succeeded_runs
    }
}

/// A way of being broken for everyone, best evidence first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Breakdown {
    /// It has rejected several people and never once let anybody in.
    NeverAuthorizes,
    /// Days of runs without one working.
    DownInHistory,
    /// Every connection it could be syncing has stopped, for several people.
    FullyDown,
}

impl BankHealth {
    fn display_name(&self) -> String {
        format!("{} ({})", self.name, self.country)
    }

    /// Whether the bank rejected people and has never once let anybody in. The callback's error code
    /// isn't stored, so a rejection by a bank that does connect is just as likely someone cancelling.
    const fn never_connected(&self) -> bool {
        self.sessions == 0 && self.failed_authorizations > 0
    }

    /// Whether every connection the bank could be syncing has stopped. Throttled ones are out of
    /// both halves: they are not failing, and they are no proof the bank works either.
    const fn is_down(&self) -> bool {
        self.sync.failing > 0 && self.sync.failing == self.sync.syncing
    }

    /// How the bank is broken for everyone who uses it, if it is: what puts it in the alert.
    fn breakdown(&self, window: &Window) -> Option<Breakdown> {
        if self.never_connected() && self.affected_users >= MIN_AFFECTED_USERS.cast_signed() {
            Some(Breakdown::NeverAuthorizes)
        } else if self.is_down_in_history(window) {
            Some(Breakdown::DownInHistory)
        } else if self.is_down() && self.sync.failing_users as u64 >= MIN_AFFECTED_USERS {
            Some(Breakdown::FullyDown)
        } else {
            None
        }
    }

    /// Whether the bank has gone this long without a single sync working, while still failing runs.
    ///
    /// The one verdict that needs no second user: a day of consecutive failed runs is not a single
    /// event someone may have caused. It does need a connection the provider isn't throttling, since
    /// a merely rate limited bank looks exactly like this in the log.
    fn is_down_in_history(&self, window: &Window) -> bool {
        self.sync.syncing > 0
            && self.history.failed_runs() >= MIN_FAILED_RUNS
            && self
                .history
                .last_success_at
                .is_none_or(|last| last < window.stale_before)
    }

    /// The verdict in one cell. `BROKEN` is the state that gets an email, so everything one bar short
    /// of it says which bar it missed.
    fn state(&self, window: &Window) -> String {
        let SyncHealth {
            live,
            rate_limited,
            failing,
            syncing,
            failing_users,
            ..
        } = &self.sync;
        match self.breakdown(window) {
            Some(Breakdown::NeverAuthorizes) => "BROKEN: never connects".to_owned(),
            _ if self.never_connected() => {
                format!("unproven: never connects, {} user(s)", self.affected_users)
            }
            Some(Breakdown::DownInHistory) => match self.history.last_success_at {
                Some(last) => format!("BROKEN: last good sync {}", window.ago(last)),
                None => format!("BROKEN: no good sync in {}d", window.history_days),
            },
            Some(Breakdown::FullyDown) => format!("BROKEN: {failing}/{syncing} not syncing"),
            None if self.is_down() => {
                format!("unproven: {failing}/{syncing} not syncing, {failing_users} user(s)")
            }
            None if *failing > 0 => format!("degraded: {failing}/{syncing} not syncing"),
            None if *live == 0 => "nobody connected".to_owned(),
            None if rate_limited == live => "throttled".to_owned(),
            None => "ok".to_owned(),
        }
    }

    /// Sort weight, so a table too long to read still opens on the banks that need a decision.
    fn severity(&self, window: &Window) -> u8 {
        if self.breakdown(window).is_some() {
            3
        } else if self.never_connected() || self.sync.failing > 0 {
            2
        } else {
            u8::from(self.sync.rate_limited > 0)
        }
    }

    /// The bank as the alert reports it, or none when it isn't broken enough to write to anybody.
    fn broken(&self, window: &Window) -> Option<BrokenBank> {
        let (command, reason) = match self.breakdown(window)? {
            Breakdown::NeverAuthorizes => (
                "banking:notify-connect-failure",
                format!(
                    "Never connected once: {} authorization(s) rejected by the bank, from {} user(s), and not a single session in {} attempt(s).",
                    self.failed_authorizations, self.affected_users, self.attempts
                ),
            ),
            Breakdown::DownInHistory => ("banking:notify-outage", self.drought(window)),
            Breakdown::FullyDown => ("banking:notify-outage", self.outage(window)),
        };

        Some(BrokenBank {
            display_name: self.display_name(),
            reason,
            notify_command: format!(
                "whisper-money {command} \"{}\" --country={}",
                shell_escaped(&self.name),
                self.country
            ),
        })
    }

    fn drought(&self, window: &Window) -> String {
        let last_good_sync = match self.history.last_success_at {
            Some(last) => format!("the last one that worked was {}", window.ago(last)),
            None => "not one of them has ever worked".to_owned(),
        };

        // Two measurements, in separate sentences on purpose: the runs are every attempt in the
        // window, the connections are the ones live right now.
        format!(
            "Not a single sync to it has worked lately: {} of its {} run(s) in the last {} day(s) failed, and {last_good_sync}. It still has {} connection(s) being retried against it, from {} user(s), and they are getting nothing.",
            self.history.failed_runs(),
            self.history.runs,
            window.history_days,
            self.sync.syncing,
            self.sync.live_users
        )
    }

    fn outage(&self, window: &Window) -> String {
        let last_sync = match self.sync.newest_failing_sync {
            Some(last) => format!("the most recent of them synced {}", window.ago(last)),
            None => "not one of them has ever synced".to_owned(),
        };
        let throttled = match self.sync.rate_limited {
            0 => String::new(),
            count => format!(" A further {count} are rate limited and left out of that count."),
        };

        format!(
            "All {} of its {} connection(s) that should be syncing have stopped, across {} user(s); {last_sync}.{throttled}",
            self.sync.failing, self.sync.syncing, self.sync.failing_users
        )
    }

    /// What share of the window's runs worked, with the run count beside it so a bank with three
    /// runs is not read as one with three hundred.
    #[allow(clippy::cast_precision_loss, reason = "a count of runs")]
    fn success_rate(&self) -> String {
        if self.history.runs == 0 {
            return "-".to_owned();
        }
        let share = (self.history.succeeded_runs as f64 / self.history.runs as f64 * 100.0).round();

        format!("{share}% of {}", self.history.runs)
    }

    fn alert_key(&self) -> String {
        format!("banking-health-alert:{}", self.key)
    }
}

/// The name inside double quotes, with the four characters a shell still expands there escaped.
fn shell_escaped(name: &str) -> String {
    let mut escaped = String::with_capacity(name.len());
    for character in name.chars() {
        if matches!(character, '"' | '\\' | '$' | '`') {
            escaped.push('\\');
        }
        escaped.push(character);
    }

    escaped
}

/// One row per bank we ever tried to connect, worst first.
async fn collect_banks(window: &Window) -> laravel::Result<Vec<BankHealth>> {
    let mut failures = authorization_failures().await?;
    let mut sync = sync_health(window).await?;
    let mut history = sync_history(window).await?;

    let mut banks: Vec<BankHealth> = attempts()
        .await?
        .into_iter()
        .map(|(key, bank)| {
            let failed = failures.swap_remove(&key);
            BankHealth {
                name: bank.aspsp_name,
                country: bank.aspsp_country,
                attempts: bank.attempts,
                users: bank.users,
                sessions: bank.sessions,
                failed_authorizations: failed.as_ref().map_or(0, |failed| failed.attempts),
                affected_users: failed.map_or(0, |failed| failed.users),
                sync: sync.swap_remove(&key).unwrap_or_default(),
                history: history.swap_remove(&key).unwrap_or_default(),
                key,
            }
        })
        .collect();
    banks.sort_by(|a, b| {
        (b.severity(window), b.sync.failing, b.users)
            .cmp(&(a.severity(window), a.sync.failing, a.users))
            .then_with(|| a.name.cmp(&b.name))
    });

    Ok(banks)
}

#[derive(FromRow)]
struct Attempts {
    aspsp_name: String,
    aspsp_country: String,
    attempts: i64,
    users: i64,
    sessions: i64,
}

/// Every bank we have ever tried to connect. Soft-deleted rows count on purpose: a bank whose every
/// attempt failed has nothing but those.
async fn attempts() -> laravel::Result<IndexMap<String, Attempts>> {
    by_bank(through_enable_banking()).await
}

/// The attempts each bank's own authorization rejected.
async fn authorization_failures() -> laravel::Result<IndexMap<String, Attempts>> {
    by_bank(failed_authorizations(through_enable_banking())).await
}

/// The connections by bank. Counting the nullable session skips the nulls, so `sessions` is the
/// authorizations that completed.
async fn by_bank(connections: db::Condition) -> laravel::Result<IndexMap<String, Attempts>> {
    let rows = db::table("banking_connections")
        .filter(connections)
        .select((
            "aspsp_name",
            "aspsp_country",
            db::raw!("count(*)").alias("attempts"),
            db::raw!("count(distinct user_id)").alias("users"),
            db::raw!("count(session_id)").alias("sessions"),
        ))
        .group_by(["aspsp_name", "aspsp_country"])
        .get::<Attempts>()
        .await?;

    Ok(rows
        .into_iter()
        .map(|row| (bank_identifier(&row.aspsp_name, &row.aspsp_country), row))
        .collect())
}

#[derive(FromRow)]
struct Runs {
    aspsp_name: String,
    aspsp_country: String,
    runs: i64,
    succeeded_runs: i64,
    last_success_at: Option<Timestamp>,
}

/// How every bank's syncs have gone over the window.
///
/// Skipped runs are left out: one nobody attempted is evidence in neither direction. The logs of
/// deleted connections count, so a week of a bank's history doesn't disappear when one of its users
/// disconnects; those of a deleted user don't, since nothing retries their connections.
async fn sync_history(window: &Window) -> laravel::Result<IndexMap<String, SyncHistory>> {
    let since = hours_before(window.now, window.history_days.saturating_mul(24))
        .strftime("%Y-%m-%d %H:%M:%S")
        .to_string();
    let succeeded = BankingSyncLogStatus::Success;
    let rows = db::table("banking_sync_logs")
        .join(
            "banking_connections",
            col("banking_connections.id").eq(col("banking_sync_logs.banking_connection_id")),
        )
        .join("users", col("users.id").eq(col("banking_connections.user_id")))
        .filter(
            col("users.deleted_at").is_null()
                & through_enable_banking()
                & col("banking_sync_logs.status").is_in([succeeded, BankingSyncLogStatus::Failed])
                & col("banking_sync_logs.created_at").ge(since),
        )
        .select((
            "banking_connections.aspsp_name",
            "banking_connections.aspsp_country",
            db::raw!("count(*)").alias("runs"),
            db::raw!("cast(sum(case when banking_sync_logs.status = {succeeded} then 1 else 0 end) as signed)")
                .alias("succeeded_runs"),
            db::raw!("max(case when banking_sync_logs.status = {succeeded} then banking_sync_logs.created_at end)")
                .alias("last_success_at"),
        ))
        .group_by(["banking_connections.aspsp_name", "banking_connections.aspsp_country"])
        .get::<Runs>()
        .await?;

    Ok(rows
        .into_iter()
        .map(|row| {
            (
                bank_identifier(&row.aspsp_name, &row.aspsp_country),
                SyncHistory {
                    runs: row.runs,
                    succeeded_runs: row.succeeded_runs,
                    last_success_at: row.last_success_at,
                },
            )
        })
        .collect())
}

#[derive(FromRow)]
struct LiveConnection {
    aspsp_name: String,
    aspsp_country: String,
    user_id: Uuid,
    status: BankingConnectionStatus,
    last_synced_at: Option<Timestamp>,
    rate_limited_until: Option<Timestamp>,
}

impl LiveConnection {
    /// Whether the provider is throttling this connection rather than failing it. Its transactions
    /// may be up to date, so counted as failing it would put a working bank in the alert, and
    /// counted as syncing it would mask one whose other connections have all stopped.
    ///
    /// The staleness window covers the gap between a backoff elapsing and the next scheduled sync.
    fn is_backing_off(&self, window: &Window) -> bool {
        self.rate_limited_until.is_some_and(|until| until > window.stale_before)
    }

    /// Whether a connection the scheduler is still retrying has stopped producing data.
    /// `consecutive_sync_failures` is not the signal: passing the cap takes the connection out of
    /// this population altogether.
    fn is_failing(&self, window: &Window) -> bool {
        self.status == BankingConnectionStatus::Error
            || self.last_synced_at.is_none_or(|last| last < window.stale_before)
    }
}

/// How the connections the scheduler is still retrying are doing.
async fn sync_health(window: &Window) -> laravel::Result<IndexMap<String, SyncHealth>> {
    let connections = db::table("banking_connections")
        .filter(explained_by_an_outage(through_enable_banking()))
        .select([
            "aspsp_name",
            "aspsp_country",
            "user_id",
            "status",
            "last_synced_at",
            "rate_limited_until",
        ])
        .get::<LiveConnection>()
        .await?;
    let mut by_bank: IndexMap<String, Vec<LiveConnection>> = IndexMap::new();
    for connection in connections {
        by_bank
            .entry(bank_identifier(&connection.aspsp_name, &connection.aspsp_country))
            .or_default()
            .push(connection);
    }

    Ok(by_bank
        .into_iter()
        .map(|(key, connections)| (key, summarise_sync(&connections, window)))
        .collect())
}

fn summarise_sync(connections: &[LiveConnection], window: &Window) -> SyncHealth {
    let syncing: Vec<&LiveConnection> = connections
        .iter()
        .filter(|connection| !connection.is_backing_off(window))
        .collect();
    let failing: Vec<&LiveConnection> = syncing
        .iter()
        .copied()
        .filter(|connection| connection.is_failing(window))
        .collect();

    SyncHealth {
        live: connections.len(),
        live_users: users(connections),
        rate_limited: connections.len() - syncing.len(),
        syncing: syncing.len(),
        failing: failing.len(),
        failing_users: users(failing.iter().copied()),
        newest_sync: connections
            .iter()
            .filter_map(|connection| connection.last_synced_at)
            .max(),
        newest_failing_sync: failing.iter().filter_map(|connection| connection.last_synced_at).max(),
    }
}

fn users<'a>(connections: impl IntoIterator<Item = &'a LiveConnection>) -> usize {
    connections
        .into_iter()
        .map(|connection| connection.user_id)
        .collect::<HashSet<_>>()
        .len()
}

fn render_report(console: &mut Console, banks: &[BankHealth], window: &Window) {
    let runs = format!("Runs ok ({}d)", window.history_days);
    let headers = [
        "Bank",
        "Country",
        "Attempts",
        "Failed auth",
        "Users",
        "Connected",
        "Live",
        "Not syncing",
        "Throttled",
        "Newest sync",
        &runs,
        "State",
    ];
    let rows: Vec<[String; 12]> = banks
        .iter()
        .map(|bank| {
            let sync = &bank.sync;
            [
                bank.name.clone(),
                bank.country.clone(),
                bank.attempts.to_string(),
                bank.failed_authorizations.to_string(),
                bank.users.to_string(),
                if bank.sessions > 0 { "yes" } else { "no" }.to_owned(),
                sync.live.to_string(),
                if sync.syncing > 0 {
                    format!("{}/{}", sync.failing, sync.syncing)
                } else {
                    "-".to_owned()
                },
                if sync.rate_limited > 0 {
                    sync.rate_limited.to_string()
                } else {
                    "-".to_owned()
                },
                sync.newest_sync
                    .map_or_else(|| "never".to_owned(), |last| window.ago(last)),
                bank.success_rate(),
                bank.state(window),
            ]
        })
        .collect();
    console_output::table(console, headers, &rows);

    let broken = banks.iter().filter(|bank| bank.broken(window).is_some()).count();
    console_output::info(
        console,
        &format!(
            "{} bank(s) on record, {broken} broken for everyone who uses them.",
            banks.len()
        ),
    );
}

/// Emails the owners about the banks that are broken for everyone, skipping any already alerted
/// about inside the window.
async fn send_alert(
    console: &mut Console,
    banks: &[BankHealth],
    window: &Window,
    repeat_after: i64,
) -> laravel::Result<u8> {
    let recipients = ReportRecipients::all().await?;
    if recipients.is_empty() {
        console_output::error(
            console,
            "REPORT_RECIPIENTS is not configured. Skipping the bank health alert.",
        );
        return Ok(1);
    }

    let broken: Vec<(&BankHealth, BrokenBank)> = banks
        .iter()
        .filter_map(|bank| Some((bank, bank.broken(window)?)))
        .collect();
    if broken.is_empty() {
        console_output::info(console, "No bank is broken for everyone. Nothing to alert about.");
        return Ok(0);
    }

    // In PHP's `database` store and format, so with `CACHE_STORE=database` there a bank either
    // backend alerted about stays quiet in the other.
    let alerted = SerializedValues::database()?;
    let mut keys = Vec::new();
    let mut fresh = Vec::new();
    for (bank, alert) in &broken {
        if alerted.string(&bank.alert_key()).await?.is_none() {
            keys.push(bank.alert_key());
            fresh.push(alert.clone());
        }
    }
    if fresh.is_empty() {
        console_output::info(
            console,
            &format!(
                "All {} broken bank(s) were already alerted about in the last {repeat_after} day(s).",
                broken.len()
            ),
        );
        return Ok(0);
    }

    let names: Vec<String> = fresh.iter().map(|bank| bank.display_name.clone()).collect();
    mail::to(recipients)
        .send(BankHealthAlertEmail {
            banks: fresh,
            repeat_after_days: repeat_after,
            looks_like_provider_outage: looks_like_provider_outage(banks, &broken),
        })
        .await?;

    // Written only once the email is out: an alert lost to a mail failure is worse than a second
    // copy of one.
    let sent_at = model_date::iso8601(window.now);
    let quiet_for = Duration::from_secs(repeat_after.unsigned_abs().saturating_mul(24 * 60 * 60));
    for key in keys {
        alerted.put_string(&key, Some(&sent_at), quiet_for).await?;
    }
    console_output::warn(
        console,
        &format!("Alerted about {} bank(s): {}.", names.len(), names.join(", ")),
    );

    Ok(0)
}

/// Whether this many banks failing at once is better explained by Enable Banking than by the banks:
/// half of everything that has a live connection, and never on the two or three that are always
/// broken. It matters because every command in the email tells users their own bank is broken.
fn looks_like_provider_outage(banks: &[BankHealth], broken: &[(&BankHealth, BrokenBank)]) -> bool {
    let connected = banks.iter().filter(|bank| bank.sync.live > 0).count();
    let down = broken.iter().filter(|(bank, _)| bank.sync.live > 0).count();

    down >= 3 && down * 2 > connected
}
