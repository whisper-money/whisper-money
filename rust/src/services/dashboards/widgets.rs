//! The dashboard on screen and the user's own widgets on it (`DashboardController`'s
//! `selectedDashboard`, `presentDashboard`, `userWidgets` and `widgetDefinitions`).

use laravel::model::ModelList;
use laravel::prelude::*;
use laravel::str::Uuid;
use serde_json::{Map, Value, json};

use crate::models::{
    Dashboard, DashboardPolicy, DashboardWidget, User, WidgetDefinition, WidgetRevision, php_date, php_json,
};

/// The `?dashboard=` value that opens the system dashboard, whatever the default is.
const SYSTEM_DASHBOARD: &str = "system";

/// Building and choosing dashboards is the paid plan's (`DashboardPolicy::create`).
///
/// # Errors
///
/// Fails when the database can't be read.
pub async fn can_build_dashboards(user: &User) -> laravel::Result<bool> {
    user.can(DashboardPolicy::create, ()).await
}

/// The default dashboard's id, on the paid plan only.
///
/// # Errors
///
/// Fails when the database can't be read.
pub async fn default_dashboard_id(user: &User) -> laravel::Result<Option<Uuid>> {
    Ok(if can_build_dashboards(user).await? {
        user.default_dashboard_id
    } else {
        None
    })
}

/// The dashboard asked for in `?dashboard=`, else the user's default; `None` is the system one. A
/// link to a dashboard that is gone or not the user's falls back to the default, and off the paid
/// plan the default is the system dashboard again.
///
/// # Errors
///
/// Fails when the database can't be read.
pub async fn selected_dashboard(user: &User, requested: Option<&str>) -> laravel::Result<Option<Dashboard>> {
    if requested == Some(SYSTEM_DASHBOARD) {
        return Ok(None);
    }

    if let Some(id) = requested.and_then(crate::rules::laravel_uuid) {
        let dashboard = Dashboard::query()
            .filter(Dashboard::id.eq(id) & Dashboard::user_id.eq(user.id))
            .first()
            .await?;
        if dashboard.is_some() {
            return Ok(dashboard);
        }
    }

    match user.default_dashboard_id {
        Some(id) if can_build_dashboards(user).await? => Dashboard::query().filter(Dashboard::id.eq(id)).first().await,
        _ => Ok(None),
    }
}

/// The user's own dashboards, for the picker.
///
/// # Errors
///
/// Fails when the database can't be read.
pub async fn owned_dashboards(user: &User) -> laravel::Result<Vec<Value>> {
    let owned = Dashboard::query()
        .filter(Dashboard::user_id.eq(user.id))
        .order_by(Dashboard::position)
        .order_by(Dashboard::created_at)
        .get()
        .await?;

    Ok(owned
        .iter()
        .map(|dashboard| json!({ "id": dashboard.id, "name": dashboard.name, "position": dashboard.position }))
        .collect())
}

/// The dashboard on screen with its widgets, in their order.
///
/// # Errors
///
/// Fails when the database can't be read.
pub async fn present_dashboard(dashboard: &Dashboard) -> laravel::Result<Value> {
    let widgets = DashboardWidget::query()
        .filter(DashboardWidget::dashboard_id.eq(dashboard.id))
        .order_by(DashboardWidget::position)
        .get()
        .await?;

    Ok(json!({
        "id": dashboard.id,
        "name": dashboard.name,
        "widgets": widgets.iter().map(|widget| json!({
            "id": widget.id,
            "system_widget": widget.system_widget,
            "widget_definition_id": widget.widget_definition_id,
            "position": widget.position,
            "width": widget.width,
            "height": widget.height,
            "config": widget.config,
        })).collect::<Vec<_>>(),
    }))
}

/// The user widgets on the dashboard on screen, by id: module, manifest, state, last error and the
/// revisions to go back to. None off the paid plan, nor on the system dashboard.
///
/// # Errors
///
/// Fails when the database can't be read.
pub async fn user_widgets(user: &User, requested: Option<&str>) -> laravel::Result<Value> {
    let Some(dashboard) = selected_dashboard(user, requested).await? else {
        return Ok(json!([]));
    };
    if !user.can(DashboardPolicy::read_widget_data, &dashboard).await? {
        return Ok(json!([]));
    }

    let mut widgets = WidgetDefinition::query()
        .filter(WidgetDefinition::on_dashboard(&dashboard))
        .get()
        .await?;
    widgets
        .load(WidgetDefinition::revisions.query(|revisions| revisions.order_by(WidgetRevision::number.desc())))
        .await?;
    if widgets.is_empty() {
        return Ok(json!([]));
    }

    Ok(Value::Object(
        widgets
            .iter()
            .map(|widget| (widget.id.to_string(), present_user_widget(widget)))
            .collect(),
    ))
}

/// As PHP's page JSON writes it: an empty object, the state or a record in it, is `[]`.
fn present_user_widget(widget: &WidgetDefinition) -> Value {
    php_json::as_php_array(&json!({
        "id": widget.id,
        "name": widget.name,
        "revision": widget.revision,
        "js": widget.compiled_js,
        "manifest": widget.manifest,
        "state": state_values(widget),
        "last_error": widget.last_error,
        "last_error_at": widget.last_error_at.map(php_date::iso8601),
        "revisions": widget.revisions.iter().map(|revision| json!({
            "number": revision.number,
            "created_via": revision.created_via,
            "restored_from": revision.restored_from,
            "created_at": revision.created_at.map(php_date::iso8601),
        })).collect::<Vec<_>>(),
    }))
}

/// Every key the manifest declares with its stored value, or its default (`stateValues`). A record
/// is always an object, even an empty one.
fn state_values(widget: &WidgetDefinition) -> Value {
    let mut values = Map::new();
    let Some(declarations) = widget.manifest.get("state").and_then(Value::as_object) else {
        return Value::Object(values);
    };

    for (key, declaration) in declarations {
        let kind = declaration.get("type").and_then(Value::as_str).unwrap_or_default();
        let stored = widget
            .state
            .as_ref()
            .and_then(|state| state.get(key))
            .map(|entry| entry["value"].clone());
        let value = stored
            .or_else(|| declaration.get("default").cloned())
            .unwrap_or_else(|| match kind {
                "string" => json!(""),
                "number" => json!(0),
                "boolean" => json!(false),
                _ => json!([]),
            });
        let value = match (kind, value) {
            ("record", Value::Array(items)) => Value::Object(
                items
                    .into_iter()
                    .enumerate()
                    .map(|(index, item)| (index.to_string(), item))
                    .collect(),
            ),
            (_, value) => value,
        };
        values.insert(key.clone(), value);
    }

    Value::Object(values)
}

/// Every widget the user's agent wrote, for edit mode to place: names and sizes only.
///
/// # Errors
///
/// Fails when the database can't be read.
pub async fn widget_definitions(user: &User) -> laravel::Result<Vec<Value>> {
    if !can_build_dashboards(user).await? {
        return Ok(Vec::new());
    }

    let widgets = WidgetDefinition::query()
        .filter(WidgetDefinition::user_id.eq(user.id))
        .order_by(WidgetDefinition::name)
        .get()
        .await?;

    Ok(widgets
        .iter()
        .map(|widget| json!({ "id": widget.id, "name": widget.name, "size": widget.manifest["size"] }))
        .collect())
}
