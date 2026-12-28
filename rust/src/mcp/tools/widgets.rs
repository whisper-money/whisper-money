//! The tools an agent writes the user's widgets with: the SDK's reference, the widget itself, its
//! state, and a look at how it is drawn.

use std::sync::LazyLock;

use laravel::prelude::*;
use regex::Regex;
use serde_json::{Map, Value, json};

use super::dashboards::{HEIGHTS, WIDTHS, present_placements};
use crate::enums::{WidgetHeight, WidgetOrigin, WidgetWidth};
use crate::http::handlers::api_v1::input::{Rule, Validator, cast_to_string};
use crate::mcp::tool::{DESTRUCTIVE, Previewed, READ, Tool, ToolCall, WRITE, refused};
use crate::models::{DashboardWidget, WidgetDefinition, WidgetRevision, model_date};
use crate::rules::laravel_uuid;
use crate::services::widgets::renderer::{self, Device, PHONE_CELL_WIDTH};
use crate::services::widgets::state::MAX_BYTES;
use crate::services::widgets::{InvalidWidget, definitions, preview, sdk_reference, state};
use crate::support::{json_encoding, loose_casts};

const THEMES: [&str; 2] = ["light", "dark"];
const DEVICES: [&str; 3] = ["desktop", "phone", "both"];

const PHONE_HINT: &str = "On the phone the widget is one narrow column: stack and wrap what sits side by side in the base classes (flex-col, flex-wrap) and widen it with @xl:, drop fixed widths and min-widths, and show less where isCompact is true.";
/// What to do after every save: look at the widget where users will.
const REVIEW_RENDERS: &str = "Call render_widget (device \"both\", the default) and review both the desktop and the phone render: fix what either reports, and any data_failures, with update_widget, and render again.";
const MISSING_CONTENT: &str = "Pass the new manifest, the new source or both.";
const MISSING_VALUES: &str = "Pass values: the state keys to write, each with its new value.";

// @parity mcp:tool:get_widget_sdk
pub static WIDGET_SDK: Tool = Tool {
    name: "get_widget_sdk",
    description: "The reference for writing a dashboard widget: manifest, sizes, data endpoints and params, SDK, allowed imports, globals, tags, attributes and CSS classes. Read it before create_widget.",
    needs_dashboards: true,
    respond: |_| Box::pin(async { sdk_reference::reference() }),
    ..READ
};

// @parity mcp:tool:get_widget
pub static WIDGET: Tool = Tool {
    name: "get_widget",
    description: "Get one of the user's widgets: manifest, TSX, revisions, where it is placed and the last runtime error the dashboard caught, with the revision it came from.",
    arguments: || {
        json!({
            "widget_id": { "description": "Id of the widget, from list_dashboards.", "type": "string" },
        })
    },
    required: &["widget_id"],
    needs_dashboards: true,
    respond_previewed: Some(|call| Box::pin(widget(call))),
    ..READ
};

// @parity mcp:tool:render_widget
pub static RENDER_WIDGET: Tool = Tool {
    name: "render_widget",
    description: "Draw a user's widget with their data on the desktop dashboard and a phone, its dialogs open if asked, and get each one's HTML, layout problems (cut-off text, overflow, empty charts) and errors.",
    arguments: || {
        json!({
            "widget_id": {
                "description": "Id of the widget, from create_widget, update_widget or list_dashboards.",
                "type": "string",
            },
            "device": {
                "description": format!("Where to draw it: \"desktop\" (its cell on the desktop grid), \"phone\" (one column, {PHONE_CELL_WIDTH}px wide, isCompact true, as tall as its content but never under its height) or \"both\", the default. Review both."),
                "enum": DEVICES,
                "type": "string",
            },
            "theme": {
                "description": "Color mode to draw it in. Defaults to light; check dark too.",
                "enum": THEMES,
                "type": "string",
            },
            "width": {
                "description": "Width of the desktop cell to draw it in; on a phone every widget takes the whole row. Defaults to the manifest's size.width; pass another of its allowed_widths to check it there.",
                "enum": WIDTHS,
                "type": "string",
            },
            "height": {
                "description": "Height of the cell (on a phone, the least it is). Defaults to the manifest's size.height.",
                "enum": HEIGHTS,
                "type": "string",
            },
            "open_dialogs": {
                "description": "Also draw every <Dialog> of the widget open, whatever its open prop says (the widget code is not changed and onOpenChange never runs), at its real size: the centred dialog at its sm, md or lg width on a desktop screen, the bottom drawer on the phone. Each device then gets a dialogs block: for each dialog its title, size, whether it is drawn as a dialog or a drawer, its box in px, the html of what the widget put in it, diagnostics, and the errors and console of that page. Lazy data loaded in the Dialog (from an effect or render) is drawn, answered with the manifest's params; tabs show their default tab. The cell is drawn as without it. Menus and popovers stay closed. Defaults to false.",
                "type": "boolean",
            },
        })
    },
    required: &["widget_id"],
    idempotent: true,
    needs_dashboards: true,
    respond: |call| Box::pin(render(call)),
    ..READ
};

// @parity mcp:tool:create_widget
pub static CREATE_WIDGET: Tool = Tool {
    name: "create_widget",
    description: "Create a dashboard widget from a manifest and TSX. Errors come back with where and why. Call get_widget_sdk first; then place it with place_widget.",
    arguments: || {
        json!({
            "manifest": {
                "description": "{ name, size: { width, height, allowed_widths?, allowed_heights? }, frame?: \"card\" | \"none\", data: { <key>: { endpoint, params?, paginate?, lazy? } }, state? }. See get_widget_sdk.",
                "type": "object",
            },
            "source": {
                "description": "The widget TSX: one module whose default export is the component. See get_widget_sdk for what it may use.",
                "type": "string",
            },
        })
    },
    required: &["manifest", "source"],
    needs_dashboards: true,
    respond_previewed: Some(|call| Box::pin(create(call))),
    ..WRITE
};

// @parity mcp:tool:update_widget
pub static UPDATE_WIDGET: Tool = Tool {
    name: "update_widget",
    description: "Save a new revision of a widget: a new manifest, new TSX or both. Every dashboard it is on draws the new one. Use it to fix the last_error get_widget reports. Lists stored state keys it drops.",
    arguments: || {
        json!({
            "widget_id": {
                "description": "Id of the widget, from list_dashboards or create_widget.",
                "type": "string",
            },
            "manifest": {
                "description": "The whole new manifest, frame included: a key left out goes back to its default. Omit it to keep the current one.",
                "type": "object",
            },
            "source": {
                "description": "The whole new TSX. Omit it to keep the current one.",
                "type": "string",
            },
        })
    },
    required: &["widget_id"],
    needs_dashboards: true,
    respond_previewed: Some(|call| Box::pin(update(call))),
    ..DESTRUCTIVE
};

// @parity mcp:tool:set_widget_state
pub static SET_WIDGET_STATE: Tool = Tool {
    name: "set_widget_state",
    description: "Write state keys a widget's manifest declares (the values the user sets from the widget), checked against their types. Keys left out stay as they are. Saves no revision.",
    arguments: || {
        json!({
            "widget_id": {
                "description": "Id of the widget, from list_dashboards or create_widget.",
                "type": "string",
            },
            "values": {
                "description": format!("The new value of each state key to write, by key, e.g. {{ \"skippedMonths\": [\"2026-08\"] }}. Each key must be one the manifest's state declares, and its value of the declared type; the whole state stays under {MAX_BYTES} bytes of JSON. get_widget gives the current values."),
                "type": "object",
            },
        })
    },
    required: &["widget_id", "values"],
    idempotent: true,
    needs_dashboards: true,
    respond: |call| Box::pin(set_state(call)),
    ..DESTRUCTIVE
};

async fn widget(call: ToolCall) -> laravel::Result<Previewed> {
    let widget = widget_of_user(&call).await?;

    widget_answer(&call, widget, Map::new()).await
}

async fn create(call: ToolCall) -> laravel::Result<Previewed> {
    Validator::new(&call.arguments)
        .field("manifest", &[Rule::Required, Rule::Array])
        .field("source", &[Rule::Required, Rule::String])
        .finish()?;
    let manifest = call.arguments.get("manifest").cloned().unwrap_or_default();
    let source = call.arguments.text("source").unwrap_or_default();
    let saved = definitions::create(&call.user, &manifest, source, WidgetOrigin::Mcp).await?;

    saved_widget(&call, saved, None).await
}

async fn update(call: ToolCall) -> laravel::Result<Previewed> {
    let widget = widget_of_user(&call).await?;
    Validator::new(&call.arguments)
        .message("manifest.required_without", MISSING_CONTENT)
        .message("source.required_without", MISSING_CONTENT)
        .field("manifest", &[Rule::RequiredWithout("source"), Rule::Array])
        .field("source", &[Rule::RequiredWithout("manifest"), Rule::String])
        .finish()?;
    let manifest = call.arguments.get("manifest").unwrap_or(&widget.manifest);
    let source = call.arguments.text("source").unwrap_or(&widget.source);
    let saved = definitions::update(&widget, manifest, source, WidgetOrigin::Mcp).await?;

    saved_widget(&call, saved, widget.state.as_ref()).await
}

async fn set_state(call: ToolCall) -> laravel::Result<Value> {
    let widget = widget_of_user(&call).await?;
    Validator::new(&call.arguments)
        .message("values.required", MISSING_VALUES)
        .message("values.min", MISSING_VALUES)
        .field("values", &[Rule::Required, Rule::Array, Rule::Min(1)])
        .finish()?;
    let values = match call.arguments.get("values") {
        Some(Value::Object(values)) => values.clone().into_iter().collect(),
        Some(Value::Array(values)) => values
            .iter()
            .enumerate()
            .map(|(key, value)| (key.to_string(), value.clone()))
            .collect(),
        _ => Vec::new(),
    };
    let widget = state::set_state(widget.id, values)
        .await?
        .map_err(|invalid| invalid_widget(&invalid, "saved"))?;

    Ok(json!({
        "saved": true,
        "widget_id": widget.id,
        "state": widget.state_entries(),
        "next": "Every dashboard the widget is on draws these values the next time it loads.",
    }))
}

async fn render(call: ToolCall) -> laravel::Result<Value> {
    let widget = widget_of_user(&call).await?;
    Validator::new(&call.arguments)
        .field("device", &[Rule::Nullable, Rule::OneOf(&DEVICES)])
        .field("theme", &[Rule::Nullable, Rule::OneOf(&THEMES)])
        .field("width", &[Rule::Nullable, Rule::OneOf(&WIDTHS)])
        .field("height", &[Rule::Nullable, Rule::OneOf(&HEIGHTS)])
        .field("open_dialogs", &[Rule::Nullable, Rule::Boolean])
        .finish()?;
    for field in ["device", "width", "height"] {
        call.refuse_blank(field)?;
    }
    let text = |field: &str| call.arguments.text(field);
    let options = renderer::Options {
        theme: text("theme").unwrap_or("light").to_owned(),
        devices: match text("device") {
            Some("desktop") => vec![Device::Desktop],
            Some("phone") => vec![Device::Phone],
            _ => vec![Device::Desktop, Device::Phone],
        },
        width: text("width").and_then(WidgetWidth::from_value),
        height: text("height").and_then(WidgetHeight::from_value),
        open_dialogs: call.arguments.get("open_dialogs").is_some_and(loose_casts::bool),
    };

    let drawn = renderer::render(&call.user, &widget, &options)
        .await?
        .map_err(|message| refused("widget", message))?;
    let renders: Renders = drawn
        .renders
        .into_iter()
        .map(|(device, drawn)| (device, readable(drawn)))
        .collect();

    Ok(json!({
        "rendered": renders.iter().all(|(_, drawn)| drawn["rendered"] == true),
        "widget_id": widget.id,
        "revision": widget.revision,
        "data_failures": drawn.data_failures,
        "renders": renders
            .iter()
            .map(|(device, drawn)| (device.as_str().to_owned(), drawn.clone()))
            .collect::<Map<_, _>>(),
        "next": next(&drawn.data_failures, &renders),
    }))
}

/// What each device drew, as the agent reads it.
type Renders = Vec<(Device, Value)>;

/// The render with its errors' stacks readable, and whether it drew at all.
fn readable(render: Map<String, Value>) -> Value {
    let mut drawn = json!({ "rendered": render["status"] == "ready" });
    for (key, value) in render {
        drawn[key] = value;
    }
    make_stacks_readable(&mut drawn["errors"]);
    if let Some(dialogs) = drawn.get_mut("dialogs") {
        make_stacks_readable(&mut dialogs["errors"]);
    }

    drawn
}

fn make_stacks_readable(errors: &mut Value) {
    for error in errors.as_array_mut().into_iter().flatten() {
        for stack in ["stack", "componentStack"] {
            error[stack] = readable_stack(&error[stack]);
        }
    }
}

fn next(data_failures: &Value, renders: &Renders) -> String {
    if !is_empty(data_failures) {
        return "The dashboard draws an error in the widget's place for these calls (a lazy one, marked lazy: true, ends its load() in \"error\" instead): fix the data_failures in the manifest with update_widget, then render it again.".to_owned();
    }
    if let Some(broken) = devices_where(renders, |drawn| drawn["rendered"] == false) {
        return format!(
            "The widget did not draw on {broken}: fix the errors with update_widget, then render it again."
        );
    }
    if let Some(failing) = devices_where(renders, |drawn| !is_empty(&drawn["errors"])) {
        return format!(
            "The widget drew but reported errors on {failing}: fix them with update_widget, then render it again."
        );
    }

    layout_next(renders) + &dialogs_note(renders) + &truncation_note(renders)
}

fn layout_next(renders: &Renders) -> String {
    let is_faulty = |drawn: &Value| !is_empty(&drawn["diagnostics"]);
    if let Some(faulty) = devices_where(renders, is_faulty) {
        let hint = if renders
            .iter()
            .any(|(device, drawn)| *device == Device::Phone && is_faulty(drawn))
        {
            format!(" {PHONE_HINT}")
        } else {
            String::new()
        };

        return format!(
            "Fix the diagnostics on {faulty} that are not intended with update_widget, then render it again. Check the html reads right too.{hint}"
        );
    }
    if renders.len() < 2 {
        return "No layout problems found here. Render it with device \"both\" before placing it: every widget is drawn on the desktop grid and on a phone.".to_owned();
    }

    "No layout problems found on desktop or phone. Read both html to check texts and figures, try theme \"dark\" and the other allowed sizes, then place it with place_widget if it is not on a dashboard yet.".to_owned()
}

/// What to do about the dialogs drawn open, when they were asked for.
fn dialogs_note(renders: &Renders) -> String {
    if renders.iter().all(|(_, drawn)| drawn.get("dialogs").is_none()) {
        return String::new();
    }

    let failed = |drawn: &Value| drawn["dialogs"]["status"] != "ready" || !is_empty(&drawn["dialogs"]["errors"]);
    if let Some(broken) = devices_where(renders, failed) {
        return format!(
            " With its dialogs open the widget failed on {broken}: read dialogs.errors, fix them with update_widget, then render it again."
        );
    }
    if let Some(none) = devices_where(renders, |drawn| is_empty(&drawn["dialogs"]["drawn"])) {
        return format!(
            " No Dialog was drawn on {none}: the widget renders none (one inside a condition that is false is not drawn)."
        );
    }
    if let Some(faulty) = devices_where(renders, |drawn| {
        any_dialog(drawn, |dialog| !is_empty(&dialog["diagnostics"]))
    }) {
        return format!(
            " Fix the diagnostics of the dialogs on {faulty} that are not intended (kinds named after the cell mean the dialog there), then render it again."
        );
    }

    " Read each dialog's html too: it is what the user sees once they open it.".to_owned()
}

fn truncation_note(renders: &Renders) -> String {
    let is_cut = |drawn: &Value| drawn["html_truncated"] == true;

    devices_where(renders, |drawn| is_cut(drawn) || any_dialog(drawn, is_cut))
        .map(|cut| format!(" The html of {cut} was cut short: render one device at a time to read more of it."))
        .unwrap_or_default()
}

fn any_dialog(drawn: &Value, test: impl Fn(&Value) -> bool) -> bool {
    drawn["dialogs"]["drawn"].as_array().into_iter().flatten().any(test)
}

/// The devices whose render passes `test`, as "desktop and phone", or `None` when none does.
fn devices_where(renders: &Renders, test: impl Fn(&Value) -> bool) -> Option<String> {
    let devices: Vec<&str> = renders
        .iter()
        .filter(|(_, drawn)| test(drawn))
        .map(|(device, _)| device.as_str())
        .collect();

    (!devices.is_empty()).then(|| devices.join(" and "))
}

fn is_empty(list: &Value) -> bool {
    list.as_array().is_some_and(Vec::is_empty)
}

/// The widget `widget_id` names. Widgets belong to one user: another's is refused like one that
/// does not exist.
pub async fn widget_of_user(call: &ToolCall) -> laravel::Result<WidgetDefinition> {
    call.refuse_lists(&["widget_id"])?;
    let id = call.arguments.get("widget_id").map(cast_to_string).unwrap_or_default();
    let found = match laravel_uuid(&id) {
        Some(id) => {
            WidgetDefinition::query()
                .filter(WidgetDefinition::user_id.eq(call.user.id) & WidgetDefinition::id.eq(id))
                .first()
                .await?
        }
        None => None,
    };

    found.ok_or_else(|| {
        refused(
            "widget_id",
            format!("No widget with id {id}. Call list_dashboards to see the user's widgets."),
        )
    })
}

/// Why a widget was not saved or placed: every reason, in the shape the agent fixes it from.
pub fn invalid_widget(invalid: &InvalidWidget, outcome: &str) -> laravel::Error {
    let reasons = json!({
        outcome: false,
        "errors": invalid.errors,
        "next": "Fix every error listed and call the tool again. get_widget_sdk lists what widgets may use.",
    });

    refused("widget", json_encoding::encode_unescaped(&reasons))
}

/// The widget just saved with its preview, or every reason it was not. `state_before` is what it
/// kept until now: the answer names the keys its new manifest no longer accepts.
async fn saved_widget(
    call: &ToolCall,
    saved: Result<WidgetDefinition, InvalidWidget>,
    state_before: Option<&Value>,
) -> laravel::Result<Previewed> {
    let widget = saved.map_err(|invalid| invalid_widget(&invalid, "saved"))?;
    let kept = widget.state.as_ref();
    let dropped: Vec<&String> = state_before
        .and_then(Value::as_object)
        .into_iter()
        .flat_map(Map::keys)
        .filter(|key| kept.is_none_or(|kept| kept.get(key.as_str()).is_none()))
        .collect();
    let is_placed = DashboardWidget::query()
        .filter(DashboardWidget::widget_definition_id.eq(widget.id))
        .exists()
        .await?;

    let mut extra = Map::from_iter([("saved".to_owned(), json!(true))]);
    if !dropped.is_empty() {
        extra.insert("state_dropped_keys".to_owned(), json!(dropped));
        extra.insert(
            "state_note".to_owned(),
            json!("The new manifest no longer declares these state keys, or declares them with a type their stored value does not fit: what the user had written in them is gone."),
        );
    }
    let next = if is_placed {
        format!("The dashboards it is on now draw this revision, on desktops and phones. {REVIEW_RENDERS}")
    } else {
        format!(
            "{REVIEW_RENDERS} Only then place it on a dashboard with place_widget (list_dashboards gives the ids, create_dashboard makes one)."
        )
    };
    extra.insert("next".to_owned(), json!(next));

    widget_answer(call, widget, extra).await
}

/// The whole widget, its code included, after `extra`, with the data calls the API refuses and the
/// preview.
async fn widget_answer(
    call: &ToolCall,
    widget: WidgetDefinition,
    mut answer: Map<String, Value>,
) -> laravel::Result<Previewed> {
    let mut widgets = [widget];
    widgets.load(WidgetDefinition::placements).await?;
    let [widget] = widgets;
    let preview = preview::payload(&call.user, &widget).await?;
    let revisions = WidgetRevision::query()
        .filter(WidgetRevision::widget_definition_id.eq(widget.id))
        .order_by(WidgetRevision::number.desc())
        .get()
        .await?;

    let mut shown = present_widget(&widget);
    shown["manifest"] = widget.manifest.clone();
    shown["source"] = json!(widget.source);
    shown["state"] = Value::Object(widget.state_entries());
    shown["revisions"] = revisions
        .iter()
        .map(|revision| {
            json!({
                "number": revision.number,
                "created_via": revision.created_via.as_str(),
                "restored_from": revision.restored_from,
                "created_at": revision.created_at.map(model_date::iso8601),
            })
        })
        .collect();
    answer.insert("data_failures".to_owned(), preview["failures"].clone());
    answer.insert("widget".to_owned(), shown);

    Ok(Previewed {
        answer: Value::Object(answer),
        preview,
    })
}

/// Load [`WidgetDefinition::placements`] first.
pub fn present_widget(widget: &WidgetDefinition) -> Value {
    let last_error = widget.last_error.clone().map(|mut error| {
        for stack in ["stack", "component_stack"] {
            error[stack] = readable_stack(&error[stack]);
        }
        error["at"] = json!(widget.last_error_at.map(model_date::iso8601));

        error
    });

    json!({
        "id": widget.id,
        "name": widget.name,
        "revision": widget.revision,
        "created_via": widget.created_via.as_str(),
        "size": widget.manifest["size"],
        "last_error": last_error,
        "placements": present_placements(&widget.placements),
    })
}

/// The first frames of a stack, with the module's own URL (a `data:` one holding the whole compiled
/// widget) shortened to `widget.js`.
fn readable_stack(stack: &Value) -> Value {
    static MODULE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"data:text/javascript[^\s]*?(:\d+:\d+)").expect("a pattern"));

    let Some(stack) = stack.as_str() else {
        return Value::Null;
    };
    let frames = stack.split('\n').take(8).collect::<Vec<_>>().join("\n");

    json!(MODULE.replace_all(&frames, "widget.js$1"))
}
