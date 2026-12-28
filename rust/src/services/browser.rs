//! `App\Services\Browser\HeadlessChromium`: runs the PHP app's own scripts that drive headless
//! Chromium, the card photographs ([`super::cards`]) and `render_widget`
//! ([`super::widgets::renderer`]).

use std::ffi::OsString;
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
    let process = Process::new([binary, script.to_string_lossy().into_owned(), argument.to_owned()])
        .timeout(timeout_seconds.seconds());

    #[expect(
        clippy::disallowed_methods,
        reason = "the process's own $HOME, not a setting of the app"
    )]
    let home = std::env::var_os("HOME");

    with_a_writable_home(process, home).run().await
}

/// The process as it is when `home` can be written to, or else with its `$HOME` moved.
fn with_a_writable_home(process: Process, home: Option<OsString>) -> Process {
    if is_writable(home) {
        process
    } else {
        process.env("HOME", std::env::temp_dir())
    }
}

/// PHP's `is_writable($home)`, which asks whether *this* user may write there: the permission
/// bits alone say yes to a home owned by somebody else.
fn is_writable(home: Option<OsString>) -> bool {
    let Some(home) = home.filter(|home| !home.is_empty()) else {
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

#[cfg(test)]
mod tests {
    use laravel::process::{self, Process};
    use laravel::testing::prelude::*;

    use super::with_a_writable_home;

    #[laravel::test(app = crate::testing::create)]
    async fn home_moves_only_when_it_cannot_be_written_to(_app: Application) -> laravel::Result<()> {
        let processes = process::fake();
        let temp = std::env::temp_dir();

        for home in [Some(temp.clone().into()), Some("/this/does/not/exist".into()), None] {
            with_a_writable_home(Process::new(["bun"]), home).run().await?;
        }

        let ran = processes.ran();
        assert_eq!(ran[0].env("HOME"), None);
        assert_eq!(ran[1].env("HOME"), Some(temp.as_os_str()));
        assert_eq!(ran[2].env("HOME"), Some(temp.as_os_str()));

        Ok(())
    }
}
