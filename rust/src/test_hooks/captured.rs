//! What the fakes recorded, as `/_test/captured/{kind}` lists it to the PHP driver: each record
//! names the PHP class its type ports ([`PortOf`]) and carries the type's fields as `payload`.
//!
//! The fakes only answer by type, so every ported mailable, notification, job and event is listed
//! below: add a line when porting one.

use std::fmt::Debug;

use laravel::event::EventFake;
use laravel::mail::{Email, MailFake, Mailable};
use laravel::notification::NotificationFake;
use laravel::queue::{Job, QueueFake};
use serde::Serialize;
use serde_json::{Value, json};

use super::probe::{ProbeEvent, ProbeJob, ProbeMail, ProbeNotification};
use super::state::{Fakes, Kind};
use crate::parity::PortOf;

/// What the fake of this kind recorded, or `None` when the test didn't turn it on: the records of
/// the types listed below, and how many others it recorded, which the driver can't name.
pub fn captured(fakes: &Fakes, kind: Kind) -> Option<Value> {
    let (records, recorded) = match kind {
        Kind::Mail => fakes.mail.as_ref().map(|fake| (mail(fake), recorded(fake)))?,
        Kind::Notifications => fakes
            .notifications
            .as_ref()
            .map(|fake| (notifications(fake), recorded(fake)))?,
        Kind::Jobs => fakes.jobs.as_ref().map(|fake| (jobs(fake), recorded(fake)))?,
        Kind::Events => fakes.events.as_ref().map(|fake| (events(fake), recorded(fake)))?,
    };
    let unrecognized = recorded.saturating_sub(records.len());

    Some(json!({ "records": records, "unrecognized": unrecognized }))
}

/// How many things a fake recorded, whatever their type. The fakes only list records by type, except
/// in their `Debug` output, which lists every record on a line of its own...
fn recorded(fake: &impl Debug) -> usize {
    format!("{fake:#?}")
        .lines()
        .filter(|line| line.starts_with("        \""))
        .count()
}

fn mail(fake: &MailFake) -> Vec<Value> {
    [mail_of::<ProbeMail>(fake)].concat()
}

fn notifications(fake: &NotificationFake) -> Vec<Value> {
    [notifications_of::<ProbeNotification>(fake)].concat()
}

fn jobs(fake: &QueueFake) -> Vec<Value> {
    [jobs_of::<ProbeJob>(fake)].concat()
}

fn events(fake: &EventFake) -> Vec<Value> {
    [events_of::<ProbeEvent>(fake)].concat()
}

fn mail_of<M: Mailable + PortOf + Serialize>(fake: &MailFake) -> Vec<Value> {
    let sent = fake
        .sent::<M>()
        .into_iter()
        .map(|sent| email::<M>(&sent, sent.mailable(), Value::Null));
    let queued = fake
        .queued::<M>()
        .into_iter()
        .map(|queued| email::<M>(&queued, queued.mailable(), json!(queued.queue())));

    sent.chain(queued).collect()
}

/// `queue` is `null` for an email sent straight away.
fn email<M: PortOf>(email: &Email, mailable: &impl Serialize, queue: Value) -> Value {
    json!({
        "class": M::PHP_CLASS,
        "to": addresses(email.to()),
        "cc": addresses(email.cc()),
        "bcc": addresses(email.bcc()),
        "subject": email.subject(),
        "queue": queue,
        "payload": payload(mailable),
    })
}

/// One record for each notifiable. `to` holds the mail addresses the mail channel reached.
fn notifications_of<N: PortOf + Serialize + Send + Sync + 'static>(fake: &NotificationFake) -> Vec<Value> {
    fake.sent::<N>()
        .into_iter()
        .map(|sent| {
            json!({
                "class": N::PHP_CLASS,
                "to": sent.mail().map(|email| addresses(email.to())).unwrap_or_default(),
                "channels": sent.mail().map(|_| vec!["mail"]).unwrap_or_default(),
                "queued": sent.queued(),
                "payload": payload(sent.notification()),
            })
        })
        .collect()
}

fn jobs_of<J: Job + PortOf + Serialize>(fake: &QueueFake) -> Vec<Value> {
    fake.pushed::<J>()
        .into_iter()
        .map(|pushed| {
            json!({
                "class": J::PHP_CLASS,
                "connection": pushed.connection(),
                "queue": pushed.queue(),
                "payload": payload(pushed.job()),
            })
        })
        .collect()
}

fn events_of<E: PortOf + Serialize + Send + Sync + 'static>(fake: &EventFake) -> Vec<Value> {
    fake.dispatched::<E>()
        .iter()
        .map(|event| json!({ "class": E::PHP_CLASS, "payload": payload(&**event) }))
        .collect()
}

fn addresses(addresses: &[laravel::mail::Address]) -> Vec<&str> {
    addresses.iter().map(laravel::mail::Address::email).collect()
}

fn payload(value: &impl Serialize) -> Value {
    serde_json::to_value(value).unwrap_or(Value::Null)
}
