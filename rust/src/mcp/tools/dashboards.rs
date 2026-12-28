//! The tools that list the user's custom dashboards, create them and place widgets on them.

use laravel::str::Uuid;
use serde_json::{Value, json};

use super::widgets::{invalid_widget, present_widget, widget_of_user};
use crate::enums::{WidgetHeight, WidgetOrigin, WidgetWidth};
use crate::http::handlers::api_v1::input::{Rule, Validator, cast_to_string};
use crate::mcp::tool::{DESTRUCTIVE, READ, Tool, ToolCall, WRITE, refused};
use crate::models::{Dashboard, DashboardWidget, WidgetDefinition};
use crate::rules::laravel_uuid;
use crate::services::dashboards::custom;
use crate::services::widgets::definitions;

pub const WIDTHS: [&str; 3] = ["1/3", "1/2", "1/1"];
pub const HEIGHTS: [&str; 3] = ["m", "l", "a"];

// @parity mcp:tool:list_dashboards
pub static DASHBOARDS: Tool = Tool {
    name: "list_dashboards",
    description: "List the user's custom dashboards with the widgets placed on each, and every widget the user has. Use the ids with place_widget, remove_widget and get_widget.",
    needs_dashboards: true,
    respond: |call| Box::pin(dashboards(call)),
    ..READ
};

// @parity mcp:tool:create_dashboard
pub static CREATE_DASHBOARD: Tool = Tool {
    name: "create_dashboard",
    description: "Create an empty custom dashboard for the user. Place widgets on it with place_widget.",
    arguments: || {
        json!({
            "name": {
                "description": "Dashboard name, up to 60 characters, in the user's language.",
                "type": "string",
            },
        })
    },
    required: &["name"],
    needs_dashboards: true,
    respond: |call| Box::pin(create(call)),
    ..WRITE
};

// @parity mcp:tool:place_widget
pub static PLACE_WIDGET: Tool = Tool {
    name: "place_widget",
    description: "Place one of the user's widgets at the end of a dashboard, at its default size or one its manifest allows. The same widget can be on several dashboards.",
    arguments: || {
        json!({
            "dashboard_id": {
                "description": "Id of the dashboard, from list_dashboards or create_dashboard.",
                "type": "string",
            },
            "widget_id": {
                "description": "Id of the widget, from list_dashboards or create_widget.",
                "type": "string",
            },
            "width": {
                "description": "Fraction of the row. Pass it with height, or neither for the default size.",
                "enum": WIDTHS,
                "type": "string",
            },
            "height": {
                "description": "m (fixed 16rem), l (fixed, two m rows) or a (the height of its content). Only a height the widget admits. Pass it with width.",
                "enum": HEIGHTS,
                "type": "string",
            },
        })
    },
    required: &["dashboard_id", "widget_id"],
    needs_dashboards: true,
    respond: |call| Box::pin(place(call)),
    ..WRITE
};

// @parity mcp:tool:remove_widget
pub static REMOVE_WIDGET: Tool = Tool {
    name: "remove_widget",
    description: "Take a widget off a dashboard by its placement_id. A widget of the user's is kept and can be placed again; a built-in one can be put back from the app.",
    arguments: || {
        json!({
            "dashboard_id": {
                "description": "Id of the dashboard, from list_dashboards.",
                "type": "string",
            },
            "placement_id": {
                "description": "The placement_id list_dashboards gives for the widget on that dashboard.",
                "type": "string",
            },
        })
    },
    required: &["dashboard_id", "placement_id"],
    needs_dashboards: true,
    respond: |call| Box::pin(remove(call)),
    ..DESTRUCTIVE
};

async fn dashboards(call: ToolCall) -> laravel::Result<Value> {
    let user = &call.user;
    let dashboards = Dashboard::query()
        .filter(Dashboard::user_id.eq(user.id))
        .order_by(Dashboard::position)
        .with(Dashboard::widgets)
        .get()
        .await?;
    let widgets = WidgetDefinition::query()
        .filter(WidgetDefinition::user_id.eq(user.id))
        .order_by(WidgetDefinition::name)
        .with(WidgetDefinition::placements)
        .get()
        .await?;

    let dashboards: Vec<Value> = dashboards
        .iter()
        .map(|dashboard| {
            json!({
                "id": dashboard.id,
                "name": dashboard.name,
                "is_default": Some(dashboard.id) == user.default_dashboard_id,
                "widgets": present_placements(&dashboard.widgets),
            })
        })
        .collect();

    Ok(json!({
        "default_dashboard_id": user.default_dashboard_id,
        "dashboards": dashboards,
        "widgets": widgets.iter().map(present_widget).collect::<Vec<_>>(),
    }))
}

async fn create(call: ToolCall) -> laravel::Result<Value> {
    Validator::new(&call.arguments)
        .field("name", &[Rule::Required, Rule::String, Rule::Max(60)])
        .finish()?;
    let name = call.arguments.text("name").unwrap_or_default();
    let dashboard = custom::create(&call.user, name, WidgetOrigin::Mcp).await?;

    Ok(json!({ "id": dashboard.id, "name": dashboard.name, "url": url(dashboard.id) }))
}

async fn place(call: ToolCall) -> laravel::Result<Value> {
    let dashboard = dashboard_of_user(&call).await?;
    let widget = widget_of_user(&call).await?;
    Validator::new(&call.arguments)
        .field("width", &[Rule::RequiredWith(&["height"]), Rule::OneOf(&WIDTHS)])
        .field("height", &[Rule::RequiredWith(&["width"]), Rule::OneOf(&HEIGHTS)])
        .finish()?;
    call.refuse_blank("width")?;
    let size = call
        .arguments
        .text("width")
        .and_then(WidgetWidth::from_value)
        .zip(call.arguments.text("height").and_then(WidgetHeight::from_value));

    let placement = definitions::place(&dashboard, &widget, size)
        .await?
        .map_err(|invalid| invalid_widget(&invalid, "placed"))?;
    let mut answer = json!({ "placed": true });
    if let (Value::Object(answer), Value::Object(placement)) = (&mut answer, present_placement(&placement)) {
        answer.extend(placement);
        answer.insert("url".to_owned(), json!(url(dashboard.id)));
    }

    Ok(answer)
}

async fn remove(call: ToolCall) -> laravel::Result<Value> {
    let dashboard = dashboard_of_user(&call).await?;
    call.refuse_lists(&["placement_id"])?;
    let id = call
        .arguments
        .get("placement_id")
        .map(cast_to_string)
        .unwrap_or_default();
    let placement = match laravel_uuid(&id) {
        Some(id) => {
            DashboardWidget::query()
                .filter(DashboardWidget::dashboard_id.eq(dashboard.id) & DashboardWidget::id.eq(id))
                .first()
                .await?
        }
        None => None,
    };
    let placement = placement.ok_or_else(|| {
        refused(
            "placement_id",
            format!(
                "No widget placed with id {id} on dashboard {}. Call list_dashboards to see valid ids.",
                dashboard.id
            ),
        )
    })?;
    let placement_id = placement.id;
    placement.delete().await?;

    Ok(json!({ "removed": true, "placement_id": placement_id, "dashboard_id": dashboard.id }))
}

/// The dashboard `dashboard_id` names. Dashboards belong to one user: another's is refused like one
/// that does not exist.
async fn dashboard_of_user(call: &ToolCall) -> laravel::Result<Dashboard> {
    call.refuse_lists(&["dashboard_id"])?;
    let id = call
        .arguments
        .get("dashboard_id")
        .map(cast_to_string)
        .unwrap_or_default();
    let found = match laravel_uuid(&id) {
        Some(id) => {
            Dashboard::query()
                .filter(Dashboard::user_id.eq(call.user.id) & Dashboard::id.eq(id))
                .first()
                .await?
        }
        None => None,
    };

    found.ok_or_else(|| {
        refused(
            "dashboard_id",
            format!("No dashboard with id {id}. Call list_dashboards to see valid ids."),
        )
    })
}

fn url(dashboard: Uuid) -> String {
    laravel::url::to(&format!("/dashboard?dashboard={dashboard}"))
}

/// The placements in the order the dashboard draws them.
pub fn present_placements(placements: &[DashboardWidget]) -> Vec<Value> {
    let mut placements: Vec<&DashboardWidget> = placements.iter().collect();
    placements.sort_by_key(|placement| placement.position);

    placements.into_iter().map(present_placement).collect()
}

fn present_placement(placement: &DashboardWidget) -> Value {
    json!({
        "placement_id": placement.id,
        "dashboard_id": placement.dashboard_id,
        "widget_id": placement.widget_definition_id,
        "system_widget": placement.system_widget.map(|widget| widget.as_str()),
        "width": placement.width.as_str(),
        "height": placement.height.as_str(),
        "position": placement.position,
    })
}
