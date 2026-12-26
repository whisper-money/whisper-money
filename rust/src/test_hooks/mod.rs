//! Support for the `/_test/*` routes, compiled only with the `test-hooks` feature.

use std::error::Error;
use std::sync::{Arc, OnceLock};

use laravel::Application;
use laravel::config::app::Environment;
use laravel::foundation::ApplicationBuilder;

pub mod captured;
pub mod exercised;
pub mod outbound;
pub mod probe;
mod state;

pub use state::{ConfigChange, Fakes, Kind, TestState};

/// The running application, so `/_test/clock` can move its clock: Laravel only exposes time
/// travel on [`Application`].
///
/// The application owns the container that holds this handle, so the two never drop, nor does the
/// database a test borrowed. That's fine for the server, but not for the Rust tests, which share a
/// process: `testing::create` leaves the handle empty.
#[derive(Default)]
pub struct TestClock(OnceLock<Application>);

impl TestClock {
    /// The application whose clock the hooks control.
    ///
    /// # Panics
    ///
    /// Panics when the application was built without [`create`].
    pub fn application(&self) -> &Application {
        self.0
            .get()
            .expect("the application was built without `test_hooks::create`")
    }
}

/// Registers the state the `/_test/*` routes change, and the clock handle, empty until [`create`].
pub fn register(builder: ApplicationBuilder, clock: Arc<TestClock>) -> ApplicationBuilder {
    builder.with_services(move |app| {
        app.instance_as(clock);
        app.instance(TestState::default());
    })
}

/// Builds the application and gives the `/_test/*` routes a handle to it.
///
/// # Errors
///
/// Fails when the application can't start, or when `APP_ENV` is anything but `local` or
/// `testing`: the hooks let anyone log in as any user.
pub fn create(builder: ApplicationBuilder) -> Result<Application, Box<dyn Error>> {
    let clock = Arc::new(TestClock::default());
    let application = register(builder, Arc::clone(&clock)).try_create()?;

    let environment = &application.config().app.env;
    if !matches!(environment, Environment::Local | Environment::Testing) {
        return Err(format!(
            "the `test-hooks` feature only runs with APP_ENV=local or APP_ENV=testing, not {}",
            environment.as_str()
        )
        .into());
    }

    clock
        .0
        .set(application.clone())
        .unwrap_or_else(|_| unreachable!("the clock is attached once, right after the application is built"));

    Ok(application)
}
