//! `App\Services\Widgets\WidgetDefinitionService`: the user widgets an agent writes, and where
//! they are placed. Who may do what is the callers' job (`WidgetDefinitionPolicy`).

use laravel::model::create;
use laravel::str::Uuid;
use serde_json::{Map, Value};

use super::InvalidWidget;
use crate::enums::{SystemWidget, WidgetHeight, WidgetWidth};
use crate::models::{Dashboard, DashboardWidget, WidgetDefinition};

/// Places `widget` on `dashboard` at `size`, or at its default one, after the dashboard's other
/// widgets: `place`.
///
/// # Errors
///
/// Fails when the database can't be written; answers [`InvalidWidget`] when the widget is not the
/// dashboard owner's, does not admit the size, or the dashboard is full.
pub async fn place(
    dashboard: &Dashboard,
    widget: &WidgetDefinition,
    size: Option<(WidgetWidth, WidgetHeight)>,
) -> laravel::Result<Result<DashboardWidget, InvalidWidget>> {
    if dashboard.user_id != widget.user_id {
        return Ok(Err(InvalidWidget::at("widget", "The widget does not exist.", None)));
    }

    let (width, height) = size.unwrap_or_else(|| widget.default_size());
    if !widget.allows_size(width, height) {
        return Ok(Err(InvalidWidget::at(
            "size",
            format!(
                "The widget does not admit the size {} × {}.",
                width.as_str(),
                height.as_str()
            ),
            Some("Use one of the sizes its manifest lists in size.allowed_widths and size.allowed_heights."),
        )));
    }

    if widget_count(dashboard).await? >= Dashboard::MAX_WIDGETS {
        return Ok(Err(InvalidWidget::at(
            "dashboard",
            format!(
                "The dashboard already holds {} widgets, the most it can.",
                Dashboard::MAX_WIDGETS
            ),
            Some("Remove one first, or place it on another dashboard."),
        )));
    }

    insert_placement(dashboard, None, Some(widget.id), (width, height))
        .await
        .map(Ok)
}

/// A new row of `dashboard_widgets` for a system widget or a user one, after the dashboard's others.
///
/// # Errors
///
/// Fails when the database can't be written.
pub async fn insert_placement(
    dashboard: &Dashboard,
    system_widget: Option<SystemWidget>,
    widget_definition_id: Option<Uuid>,
    (width, height): (WidgetWidth, WidgetHeight),
) -> laravel::Result<DashboardWidget> {
    create!(DashboardWidget {
        dashboard_id: dashboard.id,
        system_widget: system_widget,
        widget_definition_id: widget_definition_id,
        width: width,
        height: height,
        position: next_position(dashboard).await?,
    })
    .await
}

/// How many widgets `dashboard` holds.
///
/// # Errors
///
/// Fails when the database can't be read.
pub async fn widget_count(dashboard: &Dashboard) -> laravel::Result<usize> {
    let count = DashboardWidget::query()
        .filter(DashboardWidget::dashboard_id.eq(dashboard.id))
        .count()
        .await?;

    Ok(usize::try_from(count)?)
}

/// The position after the dashboard's last widget: `(int) max('position') + 1`, so the first one
/// placed is at 1.
///
/// # Errors
///
/// Fails when the database can't be read.
pub async fn next_position(dashboard: &Dashboard) -> laravel::Result<u32> {
    let last: Option<i64> = DashboardWidget::query()
        .filter(DashboardWidget::dashboard_id.eq(dashboard.id))
        .max(DashboardWidget::position)
        .await?;

    Ok(u32::try_from(last.unwrap_or(0) + 1)?)
}

/// Keeps the runtime error `widget` raised on the dashboard, unless it came from another revision
/// than the current one (`recordError()`): whether it was kept.
///
/// # Errors
///
/// Fails when the database can't be written.
pub async fn record_error(
    widget: &WidgetDefinition,
    revision: u32,
    error: Map<String, Value>,
) -> laravel::Result<bool> {
    let mut last_error = Map::from_iter([("revision".to_owned(), Value::from(revision))]);
    last_error.extend(error);
    let now = laravel::now().timestamp();

    // An Eloquent builder update, which stamps `updated_at` too.
    let updated = WidgetDefinition::query()
        .filter(WidgetDefinition::id.eq(widget.id) & WidgetDefinition::revision.eq(revision))
        .update()
        .last_error(Some(Value::Object(last_error)))
        .last_error_at(Some(now))
        .updated_at(Some(now))
        .await?;

    Ok(updated == 1)
}
