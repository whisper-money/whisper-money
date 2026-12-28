//! What the agent sees of a widget: the payload `App\Services\Widgets\WidgetPreviewPayload` hands
//! to the preview, and the page that draws it (`App\Mcp\Resources\WidgetPreview`). The page is the
//! PHP app's build (`vite.widget-preview.config.ts`), whole in one file: chat clients load it with
//! no session in the app, and `render_widget`'s browser opens it off the disk.

use std::sync::LazyLock;

use laravel::prelude::*;
use regex::Regex;
use serde_json::{Map, Value, json};

use super::data;
use super::gateway::Answer;
use super::variables::DashboardVariables;
use crate::enums::{ChartColorScheme, WidgetOrigin};
use crate::models::concerns::SoftDeletes;
use crate::models::{Account, Category, Label, User, WidgetDefinition};
use crate::support::json_encoding;

/// The preview's address, which the tools whose answer it draws name.
pub const URI: &str = "ui://whisper-money/widget-preview";

/// The key of a result's `_meta` the payload goes under; `resources/js/widgets/preview/main.tsx`
/// reads the same one.
pub const META_KEY: &str = "whisper-money/widget-preview";

/// Past this much data the preview says so instead of carrying it: chat clients cap what a tool
/// result may hold.
const MAX_DATA_BYTES: usize = 1_000_000;

const BUILD_DIRECTORY: &str = "public/build/widget-preview";

/// The library an MCP App talks to its chat client with, a copy of laravel/mcp's.
const MCP_SDK: &str = include_str!("../../../resources/mcp/mcp-sdk.min.js");

/// All the preview needs to draw `widget` as the dashboard would: its module, its data and its lazy
/// data for the user's current month, the calls the API refused, and the user's settings,
/// accounts, categories and labels (`for()`).
///
/// # Errors
///
/// Fails when the database or the gateway's limiter can't be read.
pub async fn payload(user: &User, widget: &WidgetDefinition) -> laravel::Result<Value> {
    let variables = DashboardVariables::for_month_of(user.local_today());
    let answers: Vec<(String, Answer)> = data::data(user, std::slice::from_ref(widget), &variables, WidgetOrigin::Mcp)
        .await?
        .into_iter()
        .flatten()
        .collect();
    let lazy_answers = data::lazy_data(user, widget, &variables, WidgetOrigin::Mcp).await?;

    let failures: Vec<Value> = failures(&answers, false).chain(failures(&lazy_answers, true)).collect();
    let bodies = map_or_empty_list(answers.into_iter().map(|(key, answer)| (key, answer.body)).collect());
    let lazy_bodies: Map<String, Value> = lazy_answers
        .into_iter()
        .filter(|(_, answer)| answer.status < 400)
        .map(|(key, answer)| (key, answer.body))
        .collect();
    let too_large = is_too_large(&bodies);
    let lazy_bodies = Value::Object(lazy_bodies);
    let lazy_too_large = is_too_large(&lazy_bodies);
    let (width, height) = widget.default_size();

    let mut owner = user.clone();
    std::slice::from_mut(&mut owner).load(User::setting).await?;
    let scheme = owner
        .setting
        .as_ref()
        .map_or(ChartColorScheme::default(), |setting| setting.chart_color_scheme);

    Ok(json!({
        "widget_id": widget.id,
        "name": widget.name,
        "revision": widget.revision,
        "js": widget.compiled_js,
        "size": { "width": width.as_str(), "height": height.as_str() },
        "frame": widget.frame().as_str(),
        "data": if too_large { Value::Null } else { bodies },
        "lazy_data": if lazy_too_large { Value::Null } else { lazy_bodies },
        "lazy_data_too_large": lazy_too_large,
        "data_too_large": too_large,
        // Drawn as the user left it; the preview never writes it.
        "state": widget.state_values(),
        "failures": failures,
        "currency": user.currency_code,
        "locale": user.formatting_locale(),
        "chart_color_scheme": scheme.as_str(),
        "accounts": accounts(user).await?,
        "categories": categories(user).await?,
        "labels": labels(user).await?,
    }))
}

async fn accounts(user: &User) -> laravel::Result<Value> {
    let accounts = Account::query()
        .filter(Account::user_id.eq(user.id) & Account::not_deleted())
        .with(Account::bank)
        .get()
        .await?;

    Ok(map_or_empty_list(
        accounts
            .iter()
            .map(|account| {
                let bank = account.bank.as_ref();
                let shown = json!({
                    "type": account.r#type.as_str(),
                    "bankName": bank.map(|bank| &bank.name),
                    "bankLogo": bank.and_then(|bank| bank.logo.as_ref()),
                });

                (account.id.to_string(), shown)
            })
            .collect(),
    ))
}

async fn categories(user: &User) -> laravel::Result<Value> {
    let categories = Category::query()
        .filter(Category::user_id.eq(user.id) & Category::not_deleted())
        .order_by(Category::name)
        .get()
        .await?;

    Ok(serde_json::to_value(categories)?)
}

async fn labels(user: &User) -> laravel::Result<Value> {
    let labels = Label::query()
        .filter(Label::user_id.eq(user.id) & Label::not_deleted())
        .order_by(Label::name)
        .get()
        .await?;

    Ok(labels
        .iter()
        .map(|label| json!({ "id": label.id, "name": label.name, "color": label.color }))
        .collect())
}

/// PHP writes an array with no keys as a list.
fn map_or_empty_list(entries: Map<String, Value>) -> Value {
    if entries.is_empty() {
        json!([])
    } else {
        Value::Object(entries)
    }
}

/// The data and the lazy data are measured each on its own: a large lazy call never keeps the rest
/// of the widget from drawing.
fn is_too_large(data: &Value) -> bool {
    json_encoding::encode(data).len() > MAX_DATA_BYTES
}

/// The calls the API refused. The dashboard shows a refused call in the widget's place instead of
/// drawing it; a refused lazy call only fails its `load()`.
fn failures(answers: &[(String, Answer)], lazy: bool) -> impl Iterator<Item = Value> {
    answers
        .iter()
        .filter(|(_, answer)| answer.status >= 400)
        .map(move |(key, answer)| {
            let message = answer.body["message"].as_str().map_or_else(
                || format!("The call failed with status {}.", answer.status),
                str::to_owned,
            );

            json!({ "key": key, "status": answer.status, "message": message, "lazy": lazy })
        })
}

/// The preview's HTML as a chat client loads it. Without its build it says so instead.
#[must_use]
pub fn page() -> String {
    html(
        asset("widget-preview.js", "script"),
        asset("widget-preview.css", "style"),
    )
}

/// The same HTML for `render_widget`'s browser, or `None` when the preview hasn't been built:
/// without its stylesheet the widget would be measured unstyled.
#[must_use]
pub fn document() -> Option<String> {
    let script = asset("widget-preview.js", "script")?;
    let style = asset("widget-preview.css", "style")?;

    Some(html(Some(script), Some(style)))
}

fn html(script: Option<String>, style: Option<String>) -> String {
    let body = if script.is_some() {
        r#"<div id="widget-preview"></div>"#
    } else {
        r#"<p style="font-family: sans-serif; padding: 1rem;">The widget preview is not available right now. The widget is saved: open it on the dashboard.</p>"#
    };
    let style = style.map(|css| format!("<style>{css}</style>")).unwrap_or_default();
    let script = script
        .map(|js| format!(r#"<script type="module">{js}</script>"#))
        .unwrap_or_default();

    format!(
        r#"<!DOCTYPE html>
<html lang="en">
<head>
    <meta charset="utf-8">
    <meta name="viewport" content="width=device-width, initial-scale=1">
    <title>Widget preview</title>
    <script>{MCP_SDK}</script>

    {style}
    {script}
</head>
<body class="bg-background text-foreground antialiased">
    {body}
</body>
</html>
"#
    )
}

/// A built file, safe to inline: no sequence in it can close the `tag` that holds it. `None`,
/// reported, when the preview hasn't been built.
fn asset(file: &str, tag: &str) -> Option<String> {
    static CLOSING: LazyLock<Regex> = LazyLock::new(|| Regex::new("(?i)</(script|style)").expect("a pattern"));

    let path = laravel::config().app.base_path.join(BUILD_DIRECTORY).join(file);
    let Ok(contents) = std::fs::read_to_string(&path) else {
        laravel::report(laravel::Error::msg(format!(
            "The widget preview is not built: {} is missing. Run `bun run build`.",
            path.display()
        )));
        return None;
    };

    Some(
        CLOSING
            .replace_all(&contents, |closing: &regex::Captures<'_>| {
                if closing[1].eq_ignore_ascii_case(tag) {
                    format!("<\\/{tag}")
                } else {
                    closing[0].to_owned()
                }
            })
            .into_owned(),
    )
}
