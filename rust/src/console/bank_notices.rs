//! The commands an operator writes to a bank's users with: `banking:notify-outage`,
//! `banking:notify-connect-failure` and `banking:notify-users`. They share the review, confirm,
//! send and dedupe steps of `App\Console\Commands\Concerns\NotifiesBankUsers`; what tells them apart
//! is who counts as affected.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use indexmap::{IndexMap, IndexSet};
use laravel::console::{Console, command};
use laravel::db::{self, Condition, col};
use laravel::mail::{self, Mailable};
use laravel::model::{Relation, create};
use laravel::str::Uuid;
use laravel::time::Timestamp;

use super::console_output;
use crate::enums::DripEmailType;
use crate::mail::bank_notices::{BankConnectFailedEmail, BankNoticeEmail, BankOutageEmail, locale_for, subject_of};
use crate::models::concerns::SoftDeletes;
use crate::models::{BankingConnection, User, UserMailLog};
use crate::queue::EMAILS;
use crate::services::banking::failures::{
    MIN_AFFECTED_USERS, bank_identifier, explained_by_an_outage, failed_authorizations, through_enable_banking, to_bank,
};
use crate::support::{email, strings, date_parsing};

/// Email the users whose Enable Banking connections are stuck on a bank-side outage
// @parity command:banking:notify-outage
#[command("banking:notify-outage", isolatable)]
pub async fn notify_bank_outage(
    /// The bank name as stored on the connection, e.g. "Openbank"
    aspsp: String,
    /// ISO country code, required when the bank is affected in several (e.g. ES)
    #[arg(long)]
    country: Option<String>,
    /// List the recipients without sending anything
    #[arg(long)]
    dry_run: bool,
    /// Skip the confirmation prompt
    #[arg(long)]
    force: bool,
    /// Notify users who already got this bank's outage notice
    #[arg(long)]
    resend: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let send = Send { dry_run, force, resend };
    let country = country_option(country);
    let banks = affected_banks(explained_by_an_outage(to_bank(&aspsp, country.as_deref()))).await?;
    let Some((bank_name, _)) = banks.first() else {
        report_no_outage(console, &aspsp, country.as_deref()).await?;
        return Ok(0);
    };
    let Some(country) = resolve_country(console, &banks, &aspsp, country) else {
        return Ok(1);
    };

    // Both the bank name and the country now come from the data, so the console output, the email
    // and the ledger key all agree.
    let display_name = format!("{bank_name} ({country})");
    let bank = to_bank(bank_name, Some(&country));
    let affected = explained_by_an_outage(bank.clone());
    let identifier = bank_identifier(bank_name, &country);
    let recipients = recipients(&affected, DripEmailType::BankOutage, &identifier, resend).await?;
    if recipients.is_empty() {
        console_output::info(
            console,
            &format!(
                "Nobody to notify about the {display_name} outage: everyone affected was already notified, or has since deleted their account. Use --resend to send it again."
            ),
        );
        return Ok(0);
    }

    let rows: Vec<[String; 2]> = recipients
        .iter()
        .map(|recipient| [recipient.user.email.clone(), recipient.connected_at.len().to_string()])
        .collect();
    console_output::table(console, ["Email", "Connections"], &rows);
    console_output::info(
        console,
        &format!(
            "{} user(s) to notify about the {display_name} outage.",
            recipients.len()
        ),
    );
    // The connections to the same bank left out on purpose, because this notice would be wrong for
    // them.
    let excluded = count(bank & BankingConnection::not_deleted()).await? - count(affected).await?;
    if excluded > 0 {
        console_output::warn(
            console,
            &format!(
                "Skipping {excluded} other connection(s) to {display_name}: expired, revoked, past the retry cap, or left behind by a deleted account. Those need a reconnect, not this notice."
            ),
        );
    }

    let question = format!("Send the {display_name} outage notice to {} user(s)?", recipients.len());
    if !send.confirmed(console, question).await? {
        return Ok(0);
    }
    send_and_log(console, &recipients, DripEmailType::BankOutage, &identifier, |user| {
        BankOutageEmail {
            user,
            bank_name: bank_name.clone(),
        }
    })
    .await?;

    Ok(0)
}

/// Nothing is waiting on this bank: either it has no live connection at all, or the ones it has are
/// broken for reasons an outage does not explain.
async fn report_no_outage(console: &mut Console, aspsp: &str, country: Option<&str>) -> laravel::Result<()> {
    let existing = count(to_bank(aspsp, country) & BankingConnection::not_deleted()).await?;
    if existing == 0 {
        return report_unknown_bank(console, aspsp, country).await;
    }
    console_output::warn(
        console,
        &format!(
            "{existing} connection(s) to {} exist, but none is waiting on the bank: expired, revoked, past the retry cap, or left behind by a deleted account. Those need a reconnect, not this notice.",
            typed_name(aspsp, country)
        ),
    );

    Ok(())
}

/// Email the users whose attempts to connect a bank never got past its authorization
// @parity command:banking:notify-connect-failure
#[allow(clippy::too_many_arguments, reason = "one argument per option of the command")]
#[command("banking:notify-connect-failure", isolatable)]
pub async fn notify_bank_connect_failure(
    /// The bank name as stored on the attempt, e.g. "Banco Mediolanum"
    aspsp: String,
    /// ISO country code, required when attempts span several (e.g. ES)
    #[arg(long)]
    country: Option<String>,
    /// Only notify users who tried on or after this date (e.g. 2026-06-01)
    #[arg(long)]
    since: Option<String>,
    /// List the recipients without sending anything
    #[arg(long)]
    dry_run: bool,
    /// Skip the confirmation prompt
    #[arg(long)]
    force: bool,
    /// Notify users who already got this bank's notice
    #[arg(long)]
    resend: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let send = Send { dry_run, force, resend };
    let country = country_option(country);
    let since = since_option(since)?;
    // Who gets an email is a separate question from whether the bank is broken, so the evidence
    // check below ignores this window and reads the whole history.
    let recent = |bank: Condition| match &since {
        Some(since) => failed_authorizations(bank) & Condition::from(db::raw!("created_at >= {since}")),
        None => failed_authorizations(bank),
    };

    let banks = affected_banks(recent(to_bank(&aspsp, country.as_deref()))).await?;
    let Some((bank_name, _)) = banks.first() else {
        report_no_failures(console, &aspsp, country.as_deref()).await?;
        return Ok(0);
    };
    let Some(country) = resolve_country(console, &banks, &aspsp, country) else {
        return Ok(1);
    };

    let display_name = format!("{bank_name} ({country})");
    let bank = to_bank(bank_name, Some(&country));
    if !is_proven_broken(console, &bank, &display_name).await? {
        return Ok(1);
    }

    let identifier = bank_identifier(bank_name, &country);
    let recipients = recipients(&recent(bank), DripEmailType::BankConnectFailed, &identifier, resend).await?;
    if recipients.is_empty() {
        console_output::info(
            console,
            &format!(
                "Nobody to notify about {display_name}: everyone who tried was already notified, or has since deleted their account. Use --resend to send it again."
            ),
        );
        return Ok(0);
    }

    // When each user last tried shows who is still waiting and who gave up months ago.
    let rows: Vec<[String; 3]> = recipients
        .iter()
        .map(|recipient| {
            let last = recipient.connected_at.iter().flatten().max();
            [
                recipient.user.email.clone(),
                recipient.connected_at.len().to_string(),
                last.map_or_else(String::new, |at| at.strftime("%Y-%m-%d %H:%M:%S").to_string()),
            ]
        })
        .collect();
    console_output::table(console, ["Email", "Failed attempts", "Last attempt"], &rows);
    console_output::info(
        console,
        &format!(
            "{} user(s) tried and failed to connect {display_name}.",
            recipients.len()
        ),
    );

    let question = format!(
        "Tell {} user(s) that {display_name} cannot be connected?",
        recipients.len()
    );
    if !send.confirmed(console, question).await? {
        return Ok(0);
    }
    send_and_log(
        console,
        &recipients,
        DripEmailType::BankConnectFailed,
        &identifier,
        |user| BankConnectFailedEmail {
            user,
            bank_name: bank_name.clone(),
        },
    )
    .await?;

    Ok(0)
}

/// `--since` as `Carbon::parse` reads it, written the way PHP binds it: its own wall clock.
fn since_option(since: Option<String>) -> laravel::Result<Option<String>> {
    let Some(since) = since.filter(|since| !since.is_empty() && since != "0") else {
        return Ok(None);
    };

    date_parsing::carbon_parse(&since, laravel::now().timestamp())
        .map(|moment| Some(moment.date_time_string()))
        .ok_or_else(|| laravel::Error::msg(format!("Could not parse '{since}' as a date.")))
}

/// Whether the data proves the bank cannot be connected, rather than one person having had a bad
/// time with it.
///
/// Two things must hold. The bank must never have produced a session for anybody: the callback
/// error code is not stored, so a single failed attempt can't be told apart from someone cancelling
/// at the bank, and for a bank that does connect this notice would call that cancellation a bank
/// failure. And more than one person must have hit it, because the email says it is failing for
/// everyone who tries.
async fn is_proven_broken(console: &mut Console, bank: &Condition, display_name: &str) -> laravel::Result<bool> {
    let sessions = count(bank.clone() & BankingConnection::session_id.is_not_null()).await?;
    if sessions > 0 {
        console_output::error(
            console,
            &format!("{display_name} has completed {sessions} authorization(s), so it does connect."),
        );
        console.line(
            "This notice is only for banks that have never once connected: anywhere else a failed callback can just be someone cancelling at the bank, and telling them it was the bank would be wrong. Read the authorization errors in Sentry first.",
        );
        return Ok(false);
    }

    let failed = failed_authorizations(bank.clone());
    let attempts = count(failed.clone()).await?;
    let affected = BankingConnection::query()
        .filter(failed)
        .distinct()
        .pluck::<_, Uuid>(BankingConnection::user_id)
        .await?
        .len() as u64;
    if affected < MIN_AFFECTED_USERS {
        console_output::error(
            console,
            &format!(
                "Only {affected} user(s) have ever hit a failed authorization at {display_name}, over {attempts} attempt(s)."
            ),
        );
        console.line(
            "That is too little to claim the bank is broken: one person's attempts look the same whether the connector failed or they cancelled at the bank. Read the authorization errors in Sentry and write to them by hand instead.",
        );
        return Ok(false);
    }

    console_output::info(
        console,
        &format!(
            "{display_name} has never connected: {attempts} failed attempt(s) from {affected} user(s), and not one session."
        ),
    );
    Ok(true)
}

/// Nothing to report for this bank: either no attempt of its own ever failed, or the name does not
/// match anything we have seen.
async fn report_no_failures(console: &mut Console, aspsp: &str, country: Option<&str>) -> laravel::Result<()> {
    let attempts = count(to_bank(aspsp, country)).await?;
    if attempts == 0 {
        return report_unknown_bank(console, aspsp, country).await;
    }
    console_output::info(
        console,
        &format!(
            "None of the {attempts} connection attempt(s) to {} came back as a bank error, so there is nobody to apologise to.",
            typed_name(aspsp, country)
        ),
    );

    Ok(())
}

/// Email the users connected to one Enable Banking bank a notice written as a Markdown file
// @parity command:banking:notify-users
#[allow(clippy::too_many_arguments, reason = "one argument per option of the command")]
#[command("banking:notify-users", isolatable)]
pub async fn notify_bank_users(
    /// The bank name as stored on the connection, e.g. "Trade Republic"
    aspsp: String,
    /// Path to the notice, with or without its locale suffix, e.g. resources/notices/my-notice
    notice: String,
    /// ISO country code, to notify one country of a bank present in several (e.g. ES)
    #[arg(long)]
    country: Option<String>,
    /// List the recipients without sending anything
    #[arg(long)]
    dry_run: bool,
    /// Skip the confirmation prompt
    #[arg(long)]
    force: bool,
    /// Notify users who already got this notice
    #[arg(long)]
    resend: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let send = Send { dry_run, force, resend };
    let base = notice_base(&notice);
    let Some(notices) = read_notices(console, base)? else {
        return Ok(1);
    };

    let country = country_option(country);
    let banks = affected_banks(to_bank(&aspsp, country.as_deref()) & BankingConnection::not_deleted()).await?;
    // The bank name comes from the data, so the console output and the ledger key agree however the
    // operator typed it.
    let Some((bank_name, _)) = banks.first() else {
        report_unknown_bank(console, &aspsp, country.as_deref()).await?;
        return Ok(0);
    };
    let mut countries: Vec<&str> = banks.iter().map(|(_, country)| country.as_str()).collect();
    countries.sort_unstable();
    let display_name = format!("{bank_name} ({})", countries.join(", "));
    // The ledger key carries the notice as well as the bank, because the second notice ever sent to
    // a bank must not be suppressed by the first. The country is left out on purpose: the ledger is
    // per user, so a whole-bank run and a --country run cannot overlap.
    let file_name = Path::new(base)
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let identifier = strings::slug(&format!("{bank_name}-{file_name}"));

    let connected = to_bank(bank_name, country.as_deref()) & BankingConnection::not_deleted();
    let recipients = recipients(&connected, DripEmailType::BankNotice, &identifier, resend).await?;
    if recipients.is_empty() {
        console_output::info(
            console,
            &format!(
                "Nobody to notify at {display_name}: everyone connected already got this notice, or has since deleted their account. Use --resend to send it again."
            ),
        );
        return Ok(0);
    }

    // This copy was written outside the codebase, so the operator reviewing it here is the only
    // check it gets.
    let subjects: Vec<[String; 2]> = notices
        .iter()
        .map(|(locale, notice)| [locale.clone(), subject_of(notice).unwrap_or_default()])
        .collect();
    console_output::table(console, ["Locale", "Subject"], &subjects);
    let rows: Vec<[String; 3]> = recipients
        .iter()
        .map(|recipient| {
            [
                recipient.user.email.clone(),
                recipient.connected_at.len().to_string(),
                locale_for(&notices, recipient.user.preferred_locale()).to_owned(),
            ]
        })
        .collect();
    console_output::table(console, ["Email", "Connections", "Reads"], &rows);
    console_output::info(
        console,
        &format!("{} user(s) connected to {display_name} to notify.", recipients.len()),
    );

    let question = format!(
        "Send \"{}\" to {} user(s) connected to {display_name}?",
        subject_of(&notices["en"]).unwrap_or_default(),
        recipients.len()
    );
    if !send.confirmed(console, question).await? {
        return Ok(0);
    }
    send_and_log(console, &recipients, DripEmailType::BankNotice, &identifier, |user| {
        BankNoticeEmail {
            user,
            notices: notices.clone(),
        }
    })
    .await?;

    Ok(0)
}

/// The path with any locale suffix dropped, so `my-notice`, `my-notice.en.md` and `my-notice.es.md`
/// all name the same set of files.
fn notice_base(path: &str) -> &str {
    static SUFFIX: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"\.[A-Za-z]{2}([_-][A-Za-z]{2,4})?\.md$").expect("a pattern"));

    SUFFIX.find(path).map_or(path, |suffix| &path[..suffix.start()])
}

/// The notice as one Markdown body per locale, or none with the reason already reported.
fn read_notices(console: &mut Console, base: &str) -> laravel::Result<Option<IndexMap<String, String>>> {
    let mut notices = IndexMap::new();
    for file in notice_files(base) {
        let name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let name = name.strip_suffix(".md").unwrap_or(&name);
        let locale = name.rsplit('.').next().unwrap_or(name).to_owned();
        // PHP fails too, on the first mail it queues: better than a mangled one in every inbox.
        let Ok(notice) = String::from_utf8(std::fs::read(&file)?) else {
            console_output::error(console, &format!("{base}.{locale}.md is not UTF-8."));
            return Ok(None);
        };
        notices.insert(locale, notice);
    }

    if !notices.contains_key("en") {
        console_output::error(console, &format!("No English notice at {base}.en.md."));
        console.line("Every notice needs one: it is what anyone whose language has no file of its own receives.");
        return Ok(None);
    }
    for (locale, notice) in &notices {
        if subject_of(notice).is_none() {
            console_output::error(console, &format!("{base}.{locale}.md does not start with a heading."));
            console.line("The first line must be \"# Something\", which is used as the email subject.");
            return Ok(None);
        }
    }

    Ok(Some(notices))
}

/// `glob("{$base}.*.md")`, in its order. A relative path is read from the project root, where PHP's
/// `artisan` runs.
fn notice_files(base: &str) -> Vec<PathBuf> {
    let base = laravel::config().app.base_path.join(base);
    let (Some(directory), Some(name)) = (base.parent(), base.file_name()) else {
        return Vec::new();
    };
    let prefix = format!("{}.", name.to_string_lossy());
    let mut files: Vec<PathBuf> = std::fs::read_dir(directory)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .and_then(|name| name.strip_prefix(&prefix))
                .is_some_and(|rest| rest.ends_with(".md"))
        })
        .collect();
    files.sort();

    files
}

/// How the operator asked for the send to go.
struct Send {
    dry_run: bool,
    force: bool,
    resend: bool,
}

impl Send {
    /// Whether real email should go out, with the reason already reported when it should not: a dry
    /// run, or a declined confirmation.
    async fn confirmed(&self, console: &mut Console, question: String) -> laravel::Result<bool> {
        if self.dry_run {
            console_output::info(console, "[dry-run] No emails sent.");
            return Ok(false);
        }
        // --force is blanket consent for a first send. --resend is the one combination that puts a
        // second copy of the same message in a real inbox, so it is always confirmed by hand.
        if self.force && !self.resend {
            return Ok(true);
        }
        if !console.confirm(question).default(false).await? {
            console_output::info(console, "Cancelled.");
            return Ok(false);
        }

        Ok(true)
    }
}

/// A user to email, with when each of their affected connections was made.
struct Recipient {
    user: User,
    connected_at: Vec<Option<Timestamp>>,
}

/// The `--country` option, in the casing the column uses.
fn country_option(country: Option<String>) -> Option<String> {
    country
        .filter(|country| !country.is_empty() && country != "0")
        .map(|country| country.to_uppercase())
}

/// The distinct name and country pairs `affected` matches, which is how a bank gets resolved from
/// whatever the operator typed.
async fn affected_banks(affected: Condition) -> laravel::Result<Vec<(String, String)>> {
    db::table("banking_connections")
        .filter(affected)
        .select(["aspsp_name", "aspsp_country"])
        .distinct()
        .order_by("aspsp_name")
        .get()
        .await
}

/// The one country in play, or none when the operator has to disambiguate.
///
/// A bank name is not unique: Revolut alone spans five countries here. Since an Enable Banking
/// problem is per bank *and* country, guessing would mean emailing people whose bank works fine.
fn resolve_country(
    console: &mut Console,
    banks: &[(String, String)],
    aspsp: &str,
    country: Option<String>,
) -> Option<String> {
    if country.is_some() {
        return country;
    }
    let mut countries: Vec<&str> = banks
        .iter()
        .map(|(_, country)| country.as_str())
        .collect::<IndexSet<_>>()
        .into_iter()
        .collect();
    if countries.len() == 1 {
        return Some(countries[0].to_owned());
    }

    countries.sort_unstable();
    console_output::error(console, &format!("{aspsp} is affected in {}.", countries.join(", ")));
    console.line("An Enable Banking bank is identified by its country too, so re-run with --country=XX.");

    None
}

/// The users to email: one each however many connections they have to the bank, minus anyone already
/// told about it.
async fn recipients(
    affected: &Condition,
    email_type: DripEmailType,
    identifier: &str,
    resend: bool,
) -> laravel::Result<Vec<Recipient>> {
    let connected = db::exists(
        BankingConnection::query().filter(col("banking_connections.user_id").eq(col("users.id")) & affected.clone()),
    );
    let mut wanted = User::not_deleted() & connected;
    if !resend {
        wanted &= !User::mail_logs.exists_where(
            UserMailLog::email_type.eq(email_type) & UserMailLog::email_identifier.eq(identifier.to_owned()),
        );
    }
    let users = User::query().filter(wanted).order_by(User::email).get().await?;

    let connections: Vec<(Uuid, Option<Timestamp>)> = db::table("banking_connections")
        .filter(affected.clone())
        .select(["user_id", "created_at"])
        .get()
        .await?;
    let mut connected_at: HashMap<Uuid, Vec<Option<Timestamp>>> = HashMap::new();
    for (user_id, created_at) in connections {
        connected_at.entry(user_id).or_default().push(created_at);
    }

    let mut recipients = Vec::new();
    for user in users {
        if user.can_receive_emails().await? {
            let connected_at = connected_at.remove(&user.id).unwrap_or_default();
            recipients.push(Recipient { user, connected_at });
        }
    }

    Ok(recipients)
}

async fn send_and_log<M: Mailable + serde::Serialize>(
    console: &mut Console,
    recipients: &[Recipient],
    email_type: DripEmailType,
    identifier: &str,
    mailable: impl Fn(User) -> M,
) -> laravel::Result<()> {
    let mut queued = 0;
    for Recipient { user, .. } in recipients {
        // Rust checks the address and the name as it queues, where PHP leaves it to the worker: one
        // it refuses must not stop the send for everyone after it.
        if !email::is_valid(&user.email) {
            console_output::warn(console, &format!("Skipped {}: not a valid email address.", user.email));
            continue;
        }
        mail::to((user.email.as_str(), without_control_characters(&user.name)))
            .queue(mailable(user.clone()))
            .on_queue(EMAILS)
            .await?;

        // Logged when queued rather than when delivered: the ledger's job is to make a second run
        // skip whoever already got the message.
        UserMailLog::update_or_create(
            UserMailLog::user_id.eq(user.id)
                & UserMailLog::email_type.eq(email_type)
                & UserMailLog::email_identifier.eq(identifier.to_owned()),
            create!(UserMailLog {
                user_id: user.id,
                email_type: email_type,
                email_identifier: identifier.to_owned(),
                sent_at: laravel::now().timestamp(),
            }),
        )
        .await?;
        queued += 1;
    }
    console_output::info(console, &format!("Queued {queued} email(s) to the 'emails' queue."));

    Ok(())
}

/// A display name as Symfony's `Address` writes it.
fn without_control_characters(name: &str) -> String {
    name.chars().filter(|character| !character.is_ascii_control()).collect()
}

/// Explains a run that resolved nobody, so a mistyped or renamed bank does not read as "no one is
/// affected". Soft-deleted rows count as candidates here: a bank whose every attempt failed has
/// nothing but soft-deleted rows.
async fn report_unknown_bank(console: &mut Console, aspsp: &str, country: Option<&str>) -> laravel::Result<()> {
    console_output::info(
        console,
        &format!("No Enable Banking connection to {}.", typed_name(aspsp, country)),
    );

    // The usual mistake is the right name with the wrong country, so say where that bank does exist
    // before offering other names.
    let countries = distinct("aspsp_country", to_bank(aspsp, None)).await?;
    if !countries.is_empty() {
        console.line(format!("{aspsp} exists in {}.", countries.join(", ")));
        return Ok(());
    }

    let pattern = format!("%{aspsp}%");
    let similar = distinct(
        "aspsp_name",
        through_enable_banking()
            & Condition::from(db::raw!("aspsp_name like {pattern}"))
            & BankingConnection::aspsp_name.ne(aspsp),
    )
    .await?;
    if !similar.is_empty() {
        console.line(format!("Did you mean: {}?", similar.join(", ")));
    }

    Ok(())
}

async fn distinct(column: &'static str, connections: Condition) -> laravel::Result<Vec<String>> {
    db::table("banking_connections")
        .filter(connections)
        .distinct()
        .order_by(column)
        .pluck(column)
        .await
}

async fn count(connections: Condition) -> laravel::Result<u64> {
    BankingConnection::query().filter(connections).count().await
}

/// The bank as the operator typed it, with the country when they gave one.
fn typed_name(aspsp: &str, country: Option<&str>) -> String {
    match country {
        Some(country) => format!("{aspsp} ({country})"),
        None => aspsp.to_owned(),
    }
}
