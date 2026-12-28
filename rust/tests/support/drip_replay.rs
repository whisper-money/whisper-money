//! What the drip cross-checks share: wiping the tables a step starts from, recording the mails a
//! step queued, the mail logs and a command's output as both sides can compare them, and bringing
//! PHP's recorded mails to the same form.

use app::models::UserMailLog;
use app::parity::PortOf;
use laravel::db;
use laravel::mail::{MailFake, Mailable};
use laravel::str::Uuid;
use regex::Regex;
use serde_json::{Value, json};

use super::replay;

/// Starts a step from the rows PHP had before it, the `tables` it may have written emptied first.
///
/// # Errors
///
/// Fails when a statement fails.
pub async fn restore(tables: &[&str], sql: &Value) -> laravel::Result<()> {
    let mut wipe = String::from("SET FOREIGN_KEY_CHECKS=0;");
    for table in tables {
        wipe.push_str(&format!("DELETE FROM `{table}`;"));
    }
    wipe.push_str("SET FOREIGN_KEY_CHECKS=1;");
    db::default_connection()?
        .query(db::AssertSqlSafe(wipe))
        .unprepared()
        .await?;

    replay(sql).await
}

/// The parts of a mail that can't match byte for byte: a signed link's signature (each side signs
/// with its own key) and the footer's year (PHP's real clock).
pub fn normalized(text: &str) -> String {
    let signature = Regex::new("signature=[0-9a-f]{64}").expect("a pattern");
    let year = Regex::new("\u{a9} \\d{4} ").expect("a pattern");

    year.replace_all(&signature.replace_all(text, "signature=…"), "\u{a9} YEAR ")
        .into_owned()
}

/// Emails as the generator records them, whether the fake kept them as queued or as sent.
macro_rules! recorded_as {
    ($emails:expr, $class:expr, $into:expr) => {
        for email in $emails {
            let address = |address: &laravel::mail::Address| json!([address.email(), address.name()]);
            let mut headers = serde_json::Map::new();
            for (name, value) in email.headers() {
                if name.starts_with("List-Unsubscribe") {
                    headers.insert(name.clone(), json!(normalized(value)));
                }
            }
            $into.push(json!({
                "class": $class,
                "to": email.to().first().map(address),
                "from": address(email.from()),
                "reply_to": email.reply_to().iter().map(address).collect::<Vec<_>>(),
                "subject": email.subject(),
                "headers": headers,
                "html": normalized(email.html().unwrap_or_default()),
                "text": normalized(email.text().unwrap_or_default()),
            }));
        }
    };
}

/// Every `M` the step queued, as the generator records a mail.
pub fn mails_of<M: Mailable + PortOf>(fake: &MailFake, into: &mut Vec<Value>) {
    recorded_as!(fake.queued::<M>(), M::STORED_CLASS, into);
}

/// Every `M` the step sent without queueing it.
pub fn sent_mails_of<M: Mailable + PortOf>(fake: &MailFake, into: &mut Vec<Value>) {
    recorded_as!(fake.sent::<M>(), M::STORED_CLASS, into);
}

/// A mail PHP recorded, in the form `mails_of` gives Rust's.
pub fn recorded_mail(mut mail: Value) -> Value {
    // The generator's libxml (2.14 and later) writes a no-break space as is; the one CI and
    // production run, and so the Rust inliner, as `&nbsp;`.
    let html = mail["html"].as_str().unwrap_or_default().replace('\u{a0}', "&nbsp;");
    mail["html"] = json!(normalized(&html));
    mail["text"] = json!(normalized(mail["text"].as_str().unwrap_or_default()));
    // The framework writes a recipient's domain in its IDNA form, lower case, where Symfony keeps
    // the case; domains match regardless, and sign-up stores emails in lower case anyway.
    if let Some((local, domain)) = mail["to"][0].as_str().and_then(|to| to.rsplit_once('@')) {
        mail["to"][0] = json!(format!("{local}@{}", domain.to_lowercase()));
    }
    // PHP encodes no headers as an empty list.
    if mail["headers"] == json!([]) {
        mail["headers"] = json!({});
    }
    if let Some(headers) = mail["headers"].as_object_mut() {
        for value in headers.values_mut() {
            *value = json!(normalized(value.as_str().unwrap_or_default()));
        }
    }

    mail
}

/// The user's mail logs, in the generator's order.
///
/// # Errors
///
/// Fails when the logs can't be read.
pub async fn logs(user: Uuid) -> laravel::Result<Value> {
    let mut logs = UserMailLog::query()
        .filter(UserMailLog::user_id.eq(user))
        .get()
        .await?
        .into_iter()
        .map(|log| {
            json!({
                "email_type": log.email_type.as_str(),
                "email_identifier": log.email_identifier,
                "sent_at": log.sent_at.strftime("%Y-%m-%d %H:%M:%S").to_string(),
            })
        })
        .collect::<Vec<_>>();
    logs.sort_by_key(|log| format!("{}|{}", log["email_type"], log["email_identifier"]));

    Ok(json!(logs))
}

/// A command's lines as words and cells: the framework draws tables with box characters where
/// Symfony draws ASCII, and PHP's buffered output squeezes the spacing and the ellipsis.
pub fn output_lines(output: &str) -> Vec<String> {
    let spaces = Regex::new(r"\s+").expect("a pattern");
    let dots = Regex::new(r"\.{2,}").expect("a pattern");
    output
        .lines()
        .map(|line| line.replace(['│', '┆'], "|"))
        .map(|line| {
            dots.replace_all(&spaces.replace_all(line.trim(), " "), ".")
                .into_owned()
        })
        .filter(|line| !line.is_empty() && !line.starts_with(['+', '┌', '╞', '├', '└', '╰', '╭']))
        .collect()
}

/// Values in an order both sides agree on.
pub fn sorted(mut values: Vec<Value>) -> Value {
    values.sort_by_key(ToString::to_string);
    json!(values)
}
