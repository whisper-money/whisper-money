//! `App\Services\Browser\HeadlessChromium`: runs the PHP app's own scripts that drive headless
//! Chromium, the card photographs ([`super::cards`]) and `render_widget`
//! ([`super::widgets::renderer`]).

use std::path::{Path, PathBuf};

use laravel::prelude::*;
use laravel::process::Process;

use crate::config::monthly_summary::MonthlySummary;
use crate::parity;

/// Runs one of the scripts that drive headless Chromium under the configured JavaScript runtime
/// (`HeadlessChromium::run()`).
///
/// Chromium keeps its crash database under `$HOME` and dies without a writable one, but `$HOME` is
/// also where Playwright looks for the browsers it installed: so it is only moved when the one we
/// have can't be written.
///
/// # Errors
///
/// Fails when the script can't be started or runs out of time.
pub async fn run_script(
    script: &str,
    argument: &str,
    timeout_seconds: i64,
) -> laravel::Result<laravel::process::ProcessResult> {
    let binary: String = parity::config("monthly_summary.node_binary", || {
        laravel::config().section::<MonthlySummary>().node_binary.clone()
    })
    .await?;
    // Absolute, as PHP's `base_path()` is: the runtime resolves a relative script as a module name.
    let script = laravel::config().app.base_path.join(script);
    let script = std::fs::canonicalize(&script).unwrap_or(script);
    let mut process = Process::new([binary, script.to_string_lossy().into_owned(), argument.to_owned()])
        .timeout(timeout_seconds.seconds());

    if !home_is_writable() {
        process = process.env("HOME", std::env::temp_dir().to_string_lossy().into_owned());
    }

    process.run().await
}

/// PHP's `is_writable($home)`, which asks whether *this* user may write there: the permission
/// bits alone say yes to a home owned by somebody else.
fn home_is_writable() -> bool {
    let Some(home) = std::env::var_os("HOME").filter(|home| !home.is_empty()) else {
        return false;
    };
    let probe = Path::new(&home).join(format!(".wm-write-probe-{}", laravel::str::uuid()));
    let writable = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
        .is_ok();
    let _ = std::fs::remove_file(&probe);

    writable
}

/// A scratch file removed once it goes out of scope, even when the request that wrote it is
/// dropped halfway through a render.
pub struct Scratch(pub PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}
