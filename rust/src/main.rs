use std::process::ExitCode;

fn main() -> ExitCode {
    match app::build(app::configure()) {
        Ok(application) => application.run(),
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
