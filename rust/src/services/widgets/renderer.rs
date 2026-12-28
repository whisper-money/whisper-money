//! `App\Services\Widgets\WidgetRenderer`: draws one of the user's widgets in headless Chromium, with
//! their data, as the desktop dashboard and the phone one would, and says what came out on each:
//! its markup and what is wrong with its layout, measured in the browser.
//!
//! The page is the widget preview's own HTML, opened by the PHP app's `scripts/render-widget.mjs`.
//! The agent's TSX runs only inside that browser, which may reach nothing on the network. It runs
//! inside the MCP request, so the agent reads the answer in the same turn.

use std::io::Write as _;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::Path;
use std::pin::pin;

use laravel::cache;
use laravel::prelude::*;
use laravel::process::ProcessTimedOut;
use serde_json::{Map, Value, json};

use super::preview;
use crate::config::widgets::Widgets;
use crate::enums::{WidgetHeight, WidgetWidth};
use crate::models::{User, WidgetDefinition};
use crate::services::browser::{self, Scratch};
use crate::support::json_encoding::{self, Flags};

/// The script that draws, relative to the PHP app's root.
const SCRIPT: &str = "scripts/render-widget.mjs";

/// The widths of the cells of the desktop dashboard's grid, in CSS pixels: 1232 of twelve columns
/// with gaps of 24, a third spanning 4 and a half 6.
const fn cell_width(width: WidgetWidth) -> u32 {
    match width {
        WidgetWidth::OneThird => 395,
        WidgetWidth::Half => 604,
        WidgetWidth::Full => 1232,
    }
}

/// `m` is 16rem and `l` 33.5rem; `a` is as tall as its content.
const fn cell_height(height: WidgetHeight) -> Option<u32> {
    match height {
        WidgetHeight::Medium => Some(256),
        WidgetHeight::Large => Some(536),
        WidgetHeight::Auto => None,
    }
}

/// How wide every widget is on a typical phone, 390 wide with 24 of padding each side.
pub const PHONE_CELL_WIDTH: u32 = 342;

/// How long a lock outlives the browser's timeout, in seconds.
const LOCK_SECONDS_PAST_TIMEOUT: i64 = 30;

/// Past this the markup is cut, and the answer says so. The devices drawn share it.
const MAX_HTML_LENGTH: usize = 30_000;

const CRASHED: &str = "The widget could not be drawn because of an error on our side. Try once more later; if it keeps failing, carry on without render_widget.";

/// Where a widget is drawn.
// @parity enum:App\Enums\WidgetDevice
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Device {
    Desktop,
    Phone,
}

impl Device {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Desktop => "desktop",
            Self::Phone => "phone",
        }
    }
}

/// How to draw a widget: what the agent asked for.
pub struct Options {
    pub theme: String,
    pub devices: Vec<Device>,
    /// The manifest's default size when `None`.
    pub width: Option<WidgetWidth>,
    pub height: Option<WidgetHeight>,
    /// Draw each device once more with every `<Dialog>` forced open.
    pub open_dialogs: bool,
}

/// What came out.
pub struct Render {
    pub data_failures: Value,
    /// By device, in the order asked for.
    pub renders: Vec<(Device, Map<String, Value>)>,
}

/// Draws `widget` with the user's data (`render()`). The inner error is what the agent reads when
/// the browser broke or is busy, which is not the widget's fault.
///
/// # Errors
///
/// Fails when the widget's data or a lock can't be read.
pub async fn render(
    user: &User,
    widget: &WidgetDefinition,
    options: &Options,
) -> laravel::Result<Result<Render, String>> {
    let mut payload = preview::payload(user, widget).await?;
    let (default_width, default_height) = widget.default_size();
    let width = options.width.unwrap_or(default_width);
    let height = options.height.unwrap_or(default_height);
    payload["size"] = json!({ "width": width.as_str(), "height": height.as_str() });
    let data_failures = payload["failures"].clone();

    let jobs: Vec<Value> = options
        .devices
        .iter()
        .map(|device| job(*device, width, height, options.open_dialogs))
        .collect();
    let Some(page) = preview::document() else {
        return Ok(Err(crashed(
            "the widget preview is not built (public/build/widget-preview); run `bun run build`",
        )));
    };

    let config = laravel::config().section::<Widgets>().clone();
    let seconds = (config.render_timeout + LOCK_SECONDS_PAST_TIMEOUT).seconds();
    let own = cache::lock(&format!("widget-render:user:{}", user.id), seconds)?;
    let drawn = own
        .get(|| in_browser_slot(&config, draw(&page, &payload, options, &jobs, config.render_timeout)))
        .await?
        .unwrap_or_else(|| {
            Err("Another of this user's widgets is being drawn. Wait for it to finish, then try again.".to_owned())
        });

    Ok(drawn.map(|outputs| Render {
        data_failures,
        renders: options
            .devices
            .iter()
            .zip(outputs)
            .zip(&jobs)
            .map(|((device, output), job)| (*device, presented(&output, &payload["size"], &job["cell"])))
            .collect(),
    }))
}

/// Runs `drawing` holding one of the server's browser slots: every render is a Chromium process
/// inside a web request, so many at once must not take the server with them.
async fn in_browser_slot<T>(
    config: &Widgets,
    drawing: impl Future<Output = Result<T, String>>,
) -> laravel::Result<Result<T, String>> {
    let seconds = (config.render_timeout + LOCK_SECONDS_PAST_TIMEOUT).seconds();
    let mut drawing = pin!(drawing);
    for slot in 1..=config.render_concurrency.max(1) {
        let lock = cache::lock(&format!("widget-render:slot:{slot}"), seconds)?;
        let drawing = drawing.as_mut();
        if let Some(drawn) = lock.get(move || async move { Ok(drawing.await) }).await? {
            return Ok(drawn);
        }
    }

    Ok(Err(
        "Too many widgets are being drawn right now. Try again in a few seconds.".to_owned(),
    ))
}

/// What the browser is given to draw the widget on `device`: its cell and the viewport around it,
/// and the screen its dialogs are drawn open on (`renderJob()`).
fn job(device: Device, width: WidgetWidth, height: WidgetHeight, open_dialogs: bool) -> Value {
    let phone = json!({ "width": 390, "height": 844 });
    let height = cell_height(height);
    let mut job = match device {
        // The whole row, as tall as its content but never shorter than its desktop height.
        Device::Phone => json!({
            "cell": { "width": PHONE_CELL_WIDTH, "height": null, "min_height": height },
            "viewport": phone,
        }),
        Device::Desktop => json!({
            "cell": { "width": cell_width(width), "height": height },
            // An `a` cell is as tall as its content: give it room to grow into.
            "viewport": { "width": cell_width(width), "height": height.unwrap_or(2000) },
        }),
    };
    job["device"] = json!(device.as_str());
    if open_dialogs {
        let viewport = match device {
            Device::Phone => phone,
            // Wide enough for the widest dialog, and past the phone's drawer.
            Device::Desktop => json!({ "width": 1280, "height": 800 }),
        };
        job["dialogs"] = json!({ "viewport": viewport });
    }

    job
}

/// What the browser answered for each job, in order (`draw()`).
async fn draw(
    page: &str,
    payload: &Value,
    options: &Options,
    jobs: &[Value],
    timeout: i64,
) -> Result<Vec<Value>, String> {
    // As long a name as PHP's: the browser cuts what the widget logs at a length, its page's path in it.
    let scratch = Scratch(std::env::temp_dir().join(format!("wm-widget-{}", laravel::str::random(19))));
    let html = Scratch(scratch.0.with_extension("html"));
    let job = json!({
        "html": html.0.to_string_lossy(),
        "payload": payload,
        "theme": options.theme,
        "renders": jobs,
        "max_html_length": MAX_HTML_LENGTH / jobs.len().max(1),
        // The browser answers with what it has before the request gives up on it.
        "timeout_ms": timeout * 1000,
    });
    let flags = Flags {
        unescaped_unicode: true,
        ..Flags::default()
    };
    let written =
        write_private(&html.0, page).and_then(|()| write_private(&scratch.0, &json_encoding::encode_with(&job, flags)));
    let result = match written {
        Ok(()) => browser::run_script(SCRIPT, &scratch.0.to_string_lossy(), timeout + 15).await,
        Err(error) => Err(error.into()),
    };

    let result = result.map_err(|error| {
        crashed(&if error.downcast_ref::<ProcessTimedOut>().is_some() {
            format!("the browser did not answer within {timeout}s")
        } else {
            error.to_string()
        })
    })?;
    if !result.successful() {
        // stderr is Playwright's (a missing browser, a crash), never the page's.
        let stderr: String = result.error_output().trim().chars().take(500).collect();

        return Err(crashed(&format!("exit code {:?}: {stderr}", result.exit_code())));
    }

    // Stacks name the page by its scratch path, which means nothing to the agent.
    let output = result
        .output()
        .replace(&format!("file://{}", html.0.display()), "widget-preview");

    parsed(&output, jobs, options.open_dialogs).ok_or_else(|| crashed("unexpected output"))
}

/// Only the server's own user may read it: the job carries the user's money.
fn write_private(path: &Path, contents: &str) -> std::io::Result<()> {
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?
        .write_all(contents.as_bytes())
}

/// The renders of the script's output, or `None` when it isn't what it should be (`parse()`).
fn parsed(output: &str, jobs: &[Value], open_dialogs: bool) -> Option<Vec<Value>> {
    let mut output: Value = serde_json::from_str(output).ok()?;
    let Value::Array(renders) = output["renders"].take() else {
        return None;
    };
    let is_answered = renders.len() == jobs.len()
        && renders.iter().zip(jobs).all(|(render, job)| {
            render["device"] == job["device"]
                && is_well_formed(render)
                && match render.get("dialogs") {
                    Some(dialogs) => open_dialogs && are_well_formed_dialogs(dialogs),
                    None => !open_dialogs,
                }
        });

    is_answered.then_some(renders)
}

/// What the page's inspection answers for one device; a timeout carries none of it.
fn is_well_formed(render: &Value) -> bool {
    match render["timed_out"].as_bool() {
        None => false,
        Some(true) => true,
        Some(false) => {
            render["status"].is_string()
                && render["html"].is_string()
                && render["content_height"].is_i64()
                && render["diagnostics"].is_array()
                && render["errors"]
                    .as_array()
                    .is_some_and(|errors| errors.iter().all(Value::is_object))
        }
    }
}

fn are_well_formed_dialogs(dialogs: &Value) -> bool {
    match dialogs["timed_out"].as_bool() {
        None => false,
        Some(true) => true,
        Some(false) => {
            dialogs["status"].is_string()
                && dialogs["errors"].is_array()
                && dialogs["dialogs"].as_array().is_some_and(|dialogs| {
                    dialogs
                        .iter()
                        .all(|dialog| dialog["html"].is_string() && dialog["diagnostics"].is_array())
                })
        }
    }
}

/// `presentRender()`.
fn presented(output: &Value, size: &Value, cell: &Value) -> Map<String, Value> {
    let mut shown_size = json!({
        "width": size["width"],
        "height": size["height"],
        "width_px": cell["width"],
        "height_px": cell["height"],
    });
    if let Some(min_height) = cell.get("min_height") {
        shown_size["min_height_px"] = min_height.clone();
    }
    shown_size["content_height_px"] = output["content_height"].clone();

    let mut render = json!({
        "status": status(output),
        "size": shown_size,
        "diagnostics": or_empty(&output["diagnostics"]),
        "errors": errors(output, "The widget did not finish drawing in time."),
        "console": or_empty(&output["console"]),
        "html_truncated": output["truncated"] == true,
        "html": output["html"],
    });
    if let Some(dialogs) = output.get("dialogs") {
        render["dialogs"] = presented_dialogs(dialogs);
    }

    match render {
        Value::Object(render) => render,
        _ => Map::new(),
    }
}

/// What the page drawn with every dialog open answered (`presentDialogs()`).
fn presented_dialogs(output: &Value) -> Value {
    let drawn: Vec<Value> = output["dialogs"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|dialog| {
            json!({
                "title": dialog["title"],
                "size": dialog["size"],
                "drawn_as": dialog["drawn_as"],
                "width_px": dialog["width_px"],
                "height_px": dialog["height_px"],
                "content_height_px": dialog["content_height_px"],
                "scrolls": dialog["scrolls"],
                "diagnostics": dialog["diagnostics"],
                "html_truncated": dialog["truncated"] == true,
                "html": dialog["html"],
            })
        })
        .collect();

    json!({
        "status": status(output),
        "drawn": drawn,
        "errors": errors(output, "The widget did not finish drawing with its dialogs open in time."),
        "console": or_empty(&output["console"]),
    })
}

fn status(output: &Value) -> Value {
    if output["timed_out"] == true {
        json!("timeout")
    } else {
        output["status"].clone()
    }
}

fn errors(output: &Value, late: &str) -> Value {
    if output["timed_out"] == true {
        json!([{
            "phase": "timeout",
            "message": format!("{late} Look for a loop that never ends or a render that never settles."),
        }])
    } else {
        output["errors"].clone()
    }
}

fn or_empty(list: &Value) -> Value {
    if list.is_null() { json!([]) } else { list.clone() }
}

/// The renderer itself broke, not the widget: reported to us, and the agent gets nothing it could
/// act on.
fn crashed(reason: &str) -> String {
    laravel::report(laravel::Error::msg(format!("Widget renderer crashed: {reason}")));

    CRASHED.to_owned()
}
