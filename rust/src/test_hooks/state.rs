use std::collections::BTreeMap;
use std::str::FromStr;
use std::sync::{Mutex, MutexGuard, PoisonError};

use laravel::event::{self, EventFake};
use laravel::http::client::HttpFake;
use laravel::mail::{self, MailFake};
use laravel::notification::{self, NotificationFake};
use laravel::queue::{self, QueueFake};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::parity::CONFIG_KEYS;

/// What a test changed on the server through the hooks: config overrides, the pages it mounted, the
/// fakes it turned on and the outbound HTTP stubs. `/_test/reset` forgets all of it.
#[derive(Default)]
pub struct TestState {
    config: Mutex<BTreeMap<String, Value>>,
    pages: Mutex<BTreeMap<String, Value>>,
    fakes: Mutex<Fakes>,
}

/// What the application would have sent, recorded instead of sent.
#[derive(Default)]
pub struct Fakes {
    pub mail: Option<MailFake>,
    pub notifications: Option<NotificationFake>,
    pub jobs: Option<QueueFake>,
    pub events: Option<EventFake>,
    pub http: Option<HttpFake>,
    /// The requests sent through an HTTP fake that newer stubs replaced since.
    pub earlier_requests: Vec<Value>,
}

/// What `/_test/fake` can record, named as `/_test/captured/{kind}` lists it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, laravel::Enum)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Mail,
    Notifications,
    Jobs,
    Events,
}

impl FromStr for Kind {
    type Err = serde_json::Error;

    fn from_str(kind: &str) -> Result<Self, Self::Err> {
        serde_json::from_value(Value::String(kind.to_owned()))
    }
}

/// Which config keys `/_test/config` applied, and which the Rust code doesn't read.
#[derive(Debug, Default, Serialize)]
pub struct ConfigChange {
    pub applied: Vec<String>,
    pub ignored: Vec<String>,
}

impl TestState {
    /// The value a test set for this PHP config key, if any.
    pub fn config(&self, key: &str) -> Option<Value> {
        lock(&self.config).get(key).cloned()
    }

    /// Keeps the values of the keys the Rust code reads ([`CONFIG_KEYS`]) and reports the others.
    pub fn set_config(&self, values: BTreeMap<String, Value>) -> ConfigChange {
        let mut config = lock(&self.config);
        let mut change = ConfigChange::default();

        for (key, value) in values {
            if CONFIG_KEYS.contains(&key.as_str()) {
                change.applied.push(key.clone());
                config.insert(key, value);
            } else {
                change.ignored.push(key);
            }
        }

        change
    }

    /// The props of the page a test mounted at `/testing/<name>`, if it did.
    pub fn page(&self, name: &str) -> Option<Value> {
        lock(&self.pages).get(name).cloned()
    }

    pub fn mount_page(&self, name: String, props: Value) {
        lock(&self.pages).insert(name, props);
    }

    /// Starts recording these kinds instead of sending them, from scratch: faking a kind again
    /// forgets what it recorded, as a second `Mail::fake()` does in PHP.
    ///
    /// # Panics
    ///
    /// Panics outside the application's context, as the framework's fakes do.
    pub fn fake(&self, kinds: &[Kind]) {
        let mut fakes = self.fakes();

        for kind in kinds {
            match kind {
                Kind::Mail => restart(&mut fakes.mail, mail::fake),
                Kind::Notifications => restart(&mut fakes.notifications, notification::fake),
                Kind::Jobs => restart(&mut fakes.jobs, queue::fake),
                Kind::Events => restart(&mut fakes.events, event::fake),
            }
        }
    }

    /// Answers outbound HTTP with `fake` from now on, keeping what the previous fake recorded.
    pub fn stub_http(&self, fake: HttpFake) {
        let mut fakes = self.fakes();

        if let Some(previous) = fakes.http.replace(fake) {
            fakes.earlier_requests.extend(super::outbound::requests(&previous));
        }
    }

    pub fn fakes(&self) -> MutexGuard<'_, Fakes> {
        lock(&self.fakes)
    }

    /// Forgets the config overrides and mounted pages, and turns every fake off, which sends for real again.
    pub fn clear(&self) {
        lock(&self.config).clear();
        lock(&self.pages).clear();
        *self.fakes() = Fakes::default();
    }
}

/// Replaces the fake in `slot` with a fresh one. The old one goes first: the framework stacks fakes
/// and restores the previous one when a fake drops...
fn restart<T>(slot: &mut Option<T>, fake: fn() -> T) {
    drop(slot.take());
    *slot = Some(fake());
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
