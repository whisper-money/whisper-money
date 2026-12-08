use std::process::ExitCode;

#[cfg(all(feature = "test-hooks", not(debug_assertions)))]
compile_error!("the `test-hooks` feature exposes `/_test/*` routes and must never be built in release mode");

#[cfg(not(feature = "test-hooks"))]
fn main() -> ExitCode {
    app::configure().run()
}

#[cfg(feature = "test-hooks")]
fn main() -> ExitCode {
    match app::test_hooks::create(app::configure()) {
        Ok(application) => application.run(),
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
