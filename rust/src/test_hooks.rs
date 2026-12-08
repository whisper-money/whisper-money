//! Support for the `/_test/*` routes, compiled only with the `test-hooks` feature.

use std::sync::{Arc, OnceLock};

use laravel::Application;
use laravel::foundation::{ApplicationBuilder, StartupError};

/// The running application, so `/_test/clock` can move its clock: Laravel only exposes time
/// travel on [`Application`].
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

/// Builds the application and gives the `/_test/*` routes a handle to it.
///
/// # Errors
///
/// Fails when the application can't start, as [`ApplicationBuilder::try_create`] does.
pub fn create(builder: ApplicationBuilder) -> Result<Application, StartupError> {
    let clock = Arc::new(TestClock::default());
    let registered = Arc::clone(&clock);
    let application = builder
        .with_services(move |app| {
            app.instance_as(registered);
        })
        .try_create()?;

    clock
        .0
        .set(application.clone())
        .unwrap_or_else(|_| unreachable!("the clock is attached once, right after the application is built"));

    Ok(application)
}
