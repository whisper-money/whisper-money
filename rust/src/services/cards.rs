//! Photographs HTML at a size and stores the PNG where the caller asks (`App\Services\Cards\CardBrowser`
//! over `App\Services\Browser\HeadlessChromium`).
//!
//! The pictures are taken by the PHP app's own `scripts/render-card.mjs` in the same headless
//! Chromium, so a card drawn here is the card PHP draws. What a card *is* (its path, its disk, its
//! HTML) belongs to whoever owns it; this half knows nothing about what it draws.

use std::path::{Path, PathBuf};

use laravel::http::header::{self, HeaderValue};
use laravel::prelude::*;
use laravel::process::Process;
use laravel::storage;
use serde_json::json;

use crate::config::monthly_summary::MonthlySummary;

/// Seconds one render may take: a cold Chromium start plus a webfont fetch is not instant.
const TIMEOUT_SECONDS: i64 = 60;

/// Added for each card in a batch: the screenshots after the first are cheap, not free.
const TIMEOUT_PER_CARD_SECONDS: i64 = 10;

/// The script that takes the pictures, relative to the PHP app's root.
pub const SCRIPT: &str = "scripts/render-card.mjs";

/// One page written out as HTML, ready to be photographed (`CardBrowser::page()`).
pub struct Page {
    disk: &'static str,
    path: String,
    html: PathBuf,
    png: PathBuf,
    width: u32,
    height: u32,
}

impl Page {
    /// Writes `html` to scratch space; the PNG lands at `path` on `disk` once [`shoot`] runs.
    ///
    /// # Errors
    ///
    /// Fails when the scratch file can't be written.
    pub fn new(disk: &'static str, path: String, html: &str, width: u32, height: u32) -> laravel::Result<Self> {
        let html_file = std::env::temp_dir().join(format!("wm-card-{}.html", laravel::str::uuid()));
        std::fs::write(&html_file, html)?;
        let mut png = html_file.clone().into_os_string();
        png.push(".png");

        Ok(Self {
            disk,
            path,
            html: html_file,
            png: png.into(),
            width,
            height,
        })
    }
}

/// Photographs a batch of pages in one browser and stores whatever came out: a run whose browser
/// dies halfway keeps the cards it managed to draw (`CardBrowser::shoot()`).
///
/// # Errors
///
/// Fails when the browser can't be started or a page came out without a picture.
pub async fn shoot(pages: Vec<Page>) -> laravel::Result<()> {
    if pages.is_empty() {
        return Ok(());
    }

    let manifest = std::env::temp_dir().join(format!("wm-cards-{}.json", laravel::str::uuid()));
    let jobs: Vec<_> = pages
        .iter()
        .map(|page| {
            json!({
                "disk": page.disk,
                "path": page.path,
                "html": page.html,
                "png": page.png,
                "width": page.width,
                "height": page.height,
            })
        })
        .collect();

    let manifest = Scratch(manifest);

    store(&pages, &manifest.0, &serde_json::to_string(&jobs)?).await
}

/// A scratch file removed once it goes out of scope, even when the request that wrote it is
/// dropped halfway through a render.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

impl Drop for Page {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.html);
        let _ = std::fs::remove_file(&self.png);
    }
}

async fn store(pages: &[Page], manifest: &Path, jobs: &str) -> laravel::Result<()> {
    std::fs::write(manifest, jobs)?;
    let timeout = TIMEOUT_SECONDS + TIMEOUT_PER_CARD_SECONDS * i64::try_from(pages.len()).unwrap_or(i64::MAX);
    let result = run_script(SCRIPT, &manifest.to_string_lossy(), timeout).await?;

    let mut missing = 0;
    for page in pages {
        match std::fs::read(&page.png) {
            Ok(png) => storage::disk(page.disk)?.put(&page.path, png).await?,
            Err(_) => missing += 1,
        }
    }

    if missing > 0 {
        let output = if result.error_output().trim().is_empty() {
            result.output()
        } else {
            result.error_output()
        };

        return Err(laravel::Error::msg(format!(
            "Card render failed for {missing} of {} card(s): {}",
            pages.len(),
            output.trim()
        )));
    }

    Ok(())
}

/// Runs one of the scripts that drive headless Chromium under the configured JavaScript runtime
/// (`HeadlessChromium::run()`).
///
/// Chromium keeps its crash database under `$HOME` and dies without a writable one, but `$HOME` is
/// also where Playwright looks for the browsers it installed: so it is only moved when the one we
/// have can't be written.
async fn run_script(
    script: &str,
    argument: &str,
    timeout_seconds: i64,
) -> laravel::Result<laravel::process::ProcessResult> {
    let binary = laravel::config().section::<MonthlySummary>().node_binary.clone();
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

/// A drawn card as the response the screen asks for: painted inline as a preview, or saved under
/// `download_name`. Cache headers as Symfony writes them: minutes for a preview, so a redrawn card
/// replaces it soon, and its default for a download.
///
/// # Errors
///
/// Fails when the picture can't be read off the disk.
pub async fn png_response(disk: &str, path: &str, download_name: &str, preview: bool) -> laravel::Result<Response> {
    let mut response = storage::disk(disk)?.get(path).await?.into_response();
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("image/png"));
    let (disposition, name, cache) = if preview {
        (
            "inline",
            path.rsplit('/').next().unwrap_or(path),
            "max-age=300, private",
        )
    } else {
        ("attachment", download_name, "no-cache, private")
    };
    headers.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::try_from(format!("{disposition}; filename={name}"))?,
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));

    Ok(response)
}

/// The sparkle beside the Standard member badge (the `cards.partials.icon-sparkle` view).
#[must_use]
pub fn sparkle(colour: &str) -> String {
    format!(
        r#"<svg width="26" height="26" viewBox="0 0 24 24" fill="none" stroke="{colour}" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="M9.937 15.5A2 2 0 0 0 8.5 14.063l-6.135-1.582a.5.5 0 0 1 0-.962L8.5 9.936A2 2 0 0 0 9.937 8.5l1.582-6.135a.5.5 0 0 1 .963 0L14.063 8.5A2 2 0 0 0 15.5 9.937l6.135 1.581a.5.5 0 0 1 0 .964L15.5 14.063a2 2 0 0 0-1.437 1.437l-1.582 6.135a.5.5 0 0 1-.963 0z"/></svg>"#
    )
}
