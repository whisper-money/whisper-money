//! One of each thing the hooks record, sent by `/_test/probe` so the driver's own tests can check
//! the hooks end to end before the application ports anything of the kind.

use laravel::event::Event;
use laravel::mail::{Mailable, Message};
use laravel::notification;
use laravel::queue::{Queueable, job};
use serde::{Deserialize, Serialize};

use crate::models::User;
use crate::parity::PortOf;

#[derive(Debug, Clone, Serialize)]
pub struct ProbeMail {
    pub number: u32,
}

impl Mailable for ProbeMail {
    fn build(&self) -> laravel::Result<Message> {
        Ok(Message::new()
            .subject("Parity probe")
            .text(format!("Probe number {}.", self.number)))
    }
}

impl PortOf for ProbeMail {
    const STORED_CLASS: &'static str = "Tests\\Support\\Parity\\Probe\\ProbeMail";
}

#[derive(Debug, Clone, Serialize)]
pub struct ProbeNotification {
    pub number: u32,
}

#[notification]
impl ProbeNotification {
    fn mail(&self, _user: &User) -> impl Mailable {
        ProbeMail { number: self.number }
    }
}

impl PortOf for ProbeNotification {
    const STORED_CLASS: &'static str = "Tests\\Support\\Parity\\Probe\\ProbeNotification";
}

#[derive(Queueable, Serialize, Deserialize)]
pub struct ProbeJob {
    pub number: u32,
}

#[job]
impl ProbeJob {
    async fn handle(self) {}
}

impl PortOf for ProbeJob {
    const STORED_CLASS: &'static str = "Tests\\Support\\Parity\\Probe\\ProbeJob";
}

#[derive(Debug, Clone, Serialize, Event)]
pub struct ProbeEvent {
    pub number: u32,
}

impl PortOf for ProbeEvent {
    const STORED_CLASS: &'static str = "Tests\\Support\\Parity\\Probe\\ProbeEvent";
}
