//! The dashboard on screen and the user's own widgets on it (`DashboardController`'s
//! `selectedDashboard`, `presentDashboard`, `userWidgets` and `widgetDefinitions`).

use laravel::model::ModelList;
use laravel::prelude::*;
use laravel::str::Uuid;
use serde_json::{Value, json};

use crate::models::{
    Dashboard, DashboardPolicy, DashboardWidget, User, WidgetDefinition, WidgetRevision, model_date, array_json,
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
    array_json::as_decoded_array(&json!({
        "id": widget.id,
        "name": widget.name,
        "revision": widget.revision,
        "js": widget.compiled_js,
        "manifest": widget.manifest,
        "state": widget.state_values(),
        "last_error": widget.last_error,
        "last_error_at": widget.last_error_at.map(model_date::iso8601),
        "revisions": widget.revisions.iter().map(|revision| json!({
            "number": revision.number,
            "created_via": revision.created_via,
            "restored_from": revision.restored_from,
            "created_at": revision.created_at.map(model_date::iso8601),
        })).collect::<Vec<_>>(),
    }))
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
