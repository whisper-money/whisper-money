//! What a test reads of the logs, as PHP's `Log::spy()` and `Exceptions::fake()` let it: every
//! line of `INFO` and up logged on the test's thread while a capture is on, each as its fields. An
//! error passed to `laravel::report` is logged at `ERROR`, so its absence is how a test sees that
//! nothing was reported.
//!
//! One global subscriber hands each event to the capture of the thread that logged it: the test
//! runtime is single-threaded, so that thread runs the whole test. What a `spawn_blocking` logs is
//! missed, so an "unreported" assertion needs a sibling test that sees a report. A subscriber per
//! thread would race `tracing`'s callsite cache against the other tests' threads, and miss events.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Once;

use serde_json::{Value, json};
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::subscriber::Interest;
use tracing::{Event, Level, Metadata, Subscriber};

/// One event: its level and its fields, `message` included.
#[derive(Clone, Debug)]
pub struct Logged {
    pub level: Level,
    pub fields: HashMap<String, String>,
}

impl Logged {
    #[must_use]
    pub fn field(&self, name: &str) -> Option<&str> {
        self.fields.get(name).map(String::as_str)
    }
}

thread_local! {
    static CAPTURING: RefCell<Option<Rc<RefCell<Vec<Logged>>>>> = const { RefCell::new(None) };
}

/// The events captured on this thread until it drops.
pub struct Logs(Rc<RefCell<Vec<Logged>>>);

impl Logs {
    /// Starts capturing what this thread logs.
    ///
    /// # Panics
    ///
    /// Panics when another global subscriber is already installed.
    #[must_use]
    pub fn capture() -> Self {
        static INSTALL: Once = Once::new();
        INSTALL.call_once(|| {
            tracing::subscriber::set_global_default(Capture).expect("no other global subscriber");
        });
        let logged = Rc::new(RefCell::new(Vec::new()));
        CAPTURING.with(|capturing| *capturing.borrow_mut() = Some(Rc::clone(&logged)));

        Self(logged)
    }

    #[must_use]
    pub fn at(&self, level: Level) -> Vec<Logged> {
        self.0
            .borrow()
            .iter()
            .filter(|logged| logged.level == level)
            .cloned()
            .collect()
    }

    /// The `INFO` lines that say `message`, each as every other field it carries.
    #[must_use]
    pub fn infos(&self, message: &str) -> Vec<Value> {
        self.at(Level::INFO)
            .into_iter()
            .filter(|logged| logged.field("message") == Some(message))
            .map(|mut logged| {
                logged.fields.remove("message");
                json!(logged.fields)
            })
            .collect()
    }

    /// The errors reported (`Exceptions::assertReported`).
    #[must_use]
    pub fn reported(&self) -> Vec<Logged> {
        self.at(Level::ERROR)
    }
}

impl Drop for Logs {
    fn drop(&mut self) {
        CAPTURING.with(|capturing| capturing.borrow_mut().take());
    }
}

struct Fields<'a>(&'a mut HashMap<String, String>);

impl Visit for Fields<'_> {
    fn record_f64(&mut self, field: &Field, value: f64) {
        self.0.insert(field.name().to_owned(), format!("{value:?}"));
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().to_owned(), value.to_owned());
    }

    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.0.insert(field.name().to_owned(), format!("{value:?}"));
    }
}

struct Capture;

impl Subscriber for Capture {
    fn register_callsite(&self, metadata: &'static Metadata<'static>) -> Interest {
        if *metadata.level() <= Level::INFO {
            Interest::always()
        } else {
            Interest::never()
        }
    }

    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        *metadata.level() <= Level::INFO
    }

    fn new_span(&self, _span: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _span: &Id, _values: &Record<'_>) {}

    fn record_follows_from(&self, _span: &Id, _follows: &Id) {}

    fn event(&self, event: &Event<'_>) {
        CAPTURING.with(|capturing| {
            if let Some(logged) = capturing.borrow().as_ref() {
                let mut fields = HashMap::new();
                event.record(&mut Fields(&mut fields));
                logged.borrow_mut().push(Logged {
                    level: *event.metadata().level(),
                    fields,
                });
            }
        });
    }

    fn enter(&self, _span: &Id) {}

    fn exit(&self, _span: &Id) {}
}
