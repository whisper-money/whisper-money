//! `App\Http\Controllers\Dashboards\DashboardWidgetController`: places widgets on a dashboard (the
//! system's and the user's own), removes them, orders them and sizes them. The `{widget}` binding
//! is scoped to its `{dashboard}`, so a widget of another dashboard is a 404.

use laravel::model::{create, update};
use laravel::prelude::*;
use serde_json::Value;

use super::input::{self, body};
use super::management::authorize_update;
use crate::enums::{SystemWidget, WidgetHeight, WidgetWidth};
use crate::http::redirects::back;
use crate::locale::translate;
use crate::models::{Dashboard, DashboardPolicy, DashboardWidget, User, WidgetDefinition};
use crate::rules::{RawInput, laravel_uuid};
use crate::services::widgets::definitions;

/// The widget `StoreDashboardWidgetRequest` asks for, once valid: a system one or the user's own.
enum Asked {
    System(SystemWidget),
    Definition(Box<WidgetDefinition>),
}

impl Asked {
    fn allows_size(&self, (width, height): (WidgetWidth, WidgetHeight)) -> bool {
        match self {
            Self::System(widget) => widget.allows_size(width, height),
            Self::Definition(widget) => widget.allows_size(width, height),
        }
    }
}

/// `$request->filled()`, which is what `required` asks of a value.
fn filled(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::String(text)) => !text.trim().is_empty(),
        Some(Value::Array(items)) => !items.is_empty(),
        Some(Value::Object(entries)) => !entries.is_empty(),
        Some(_) => true,
    }
}

/// A size field: required when `required` says why (Laravel stops at that failure), then one of
/// the enum's values when sent at all.
fn size_field<T>(
    input: &mut RawInput,
    field: &str,
    value: Option<&Value>,
    required: Option<String>,
    from_value: impl Fn(&str) -> Option<T>,
) -> Option<T> {
    if let Some(message) = required.filter(|_| !filled(value)) {
        input.reject(field, &message);
        return None;
    }
    let parsed = value?.as_str().and_then(from_value);
    if parsed.is_none() {
        input.reject(field, &format!("The selected {field} is invalid."));
    }

    parsed
}

/// `ValidatesWidgetSize`: the size asked for, which the widget must admit.
fn check_size(
    widget_size: Option<(WidgetWidth, WidgetHeight)>,
    allows: impl FnOnce((WidgetWidth, WidgetHeight)) -> bool,
) -> laravel::Result<()> {
    if let Some(size) = widget_size
        && !allows(size)
    {
        let mut input = RawInput::default();
        input.reject("width", &translate("This widget is not available in that size."));
        return Err(input.into_errors().into());
    }

    Ok(())
}

/// `StoreDashboardWidgetRequest`: a system widget (`system_widget`) or one of the user's own
/// (`widget_definition_id`), at a size it admits or, without one, at its default size. Each system
/// widget once per dashboard, and no more than [`Dashboard::MAX_WIDGETS`].
// @parity form-request:App\Http\Requests\Dashboards\StoreDashboardWidgetRequest
async fn validated_placement(
    user: &User,
    dashboard: &Dashboard,
    body: &Value,
) -> laravel::Result<(Asked, Option<(WidgetWidth, WidgetHeight)>)> {
    let (system, definition) = (body.get("system_widget"), body.get("widget_definition_id"));
    let (width, height) = (body.get("width"), body.get("height"));
    let mut input = RawInput::default();

    let mut system_widget = None;
    if !filled(system) && !filled(definition) {
        input.reject(
            "system_widget",
            "The system widget field is required when widget definition id is not present.",
        );
    } else if let Some(value) = system {
        if filled(system) && filled(definition) {
            input.reject(
                "system_widget",
                "The system widget field prohibits widget definition id from being present.",
            );
        }
        system_widget = value.as_str().and_then(SystemWidget::from_value);
        if system_widget.is_none() {
            input.reject("system_widget", "The selected system widget is invalid.");
        }
    }

    if !filled(system) && !filled(definition) {
        input.reject(
            "widget_definition_id",
            "The widget definition id field is required when system widget is not present.",
        );
    } else if let Some(value) = definition {
        // Laravel skips `exists` on a field that already failed a rule.
        if value.as_str().and_then(laravel_uuid).is_none() {
            input.reject(
                "widget_definition_id",
                "The widget definition id field must be a valid UUID.",
            );
        } else if !input::exists(
            "widget_definitions",
            "user_id",
            user.id,
            value.as_str().unwrap_or_default(),
        )
        .await?
        {
            input.reject("widget_definition_id", "The selected widget definition id is invalid.");
        }
    }

    let required_with = |field: &str, other: &str| {
        filled(body.get(other)).then(|| format!("The {field} field is required when {other} is present."))
    };
    let width = size_field(
        &mut input,
        "width",
        width,
        required_with("width", "height"),
        WidgetWidth::from_value,
    );
    let height = size_field(
        &mut input,
        "height",
        height,
        required_with("height", "width"),
        WidgetHeight::from_value,
    );
    input.validated(Some(()))?;

    if definitions::widget_count(dashboard).await? >= Dashboard::MAX_WIDGETS {
        let mut full = RawInput::default();
        full.reject(
            "dashboard",
            &translate("A dashboard holds at most :count widgets.")
                .replace(":count", &Dashboard::MAX_WIDGETS.to_string()),
        );
        return Err(full.into_errors().into());
    }

    let asked = match definition.filter(|_| filled(definition)).and_then(Value::as_str) {
        Some(id) => Asked::Definition(Box::new(
            WidgetDefinition::query()
                .filter(WidgetDefinition::id.eq(laravel_uuid(id).or_abort(404)?))
                .first()
                .await?
                .or_abort(404)?,
        )),
        None => Asked::System(system_widget.or_abort(500)?),
    };

    if let Asked::System(widget) = asked {
        let placed = DashboardWidget::query()
            .filter(DashboardWidget::dashboard_id.eq(dashboard.id) & DashboardWidget::system_widget.eq(widget))
            .exists()
            .await?;
        if placed {
            let mut twice = RawInput::default();
            twice.reject("system_widget", &translate("This widget is already on the dashboard."));
            return Err(twice.into_errors().into());
        }
    }

    let size = width.zip(height);
    check_size(size, |size| asked.allows_size(size))?;

    Ok((asked, size))
}

/// Places a widget after the dashboard's others.
// @parity route:POST /dashboards/{dashboard}/widgets
pub async fn store(
    Authenticated(user): Authenticated<User>,
    dashboard: Dashboard,
    request: Request,
) -> laravel::Result<Redirect> {
    authorize_update(&user, &dashboard).await?;
    let (asked, size) = validated_placement(&user, &dashboard, &body(&request)?).await?;

    match asked {
        Asked::Definition(widget) => {
            if let Err(invalid) = definitions::place(&dashboard, &widget, size).await? {
                return Err(invalid.into_validation("widget_definition_id").into());
            }
        }
        Asked::System(widget) => {
            let (width, height) = size.unwrap_or_else(|| widget.default_size());
            create!(DashboardWidget {
                dashboard_id: dashboard.id,
                system_widget: widget,
                width: width,
                height: height,
                position: definitions::next_position(&dashboard).await?,
            })
            .await?;
        }
    }

    Ok(back(&request))
}

/// `UpdateDashboardWidgetRequest`: a size the widget admits.
// @parity form-request:App\Http\Requests\Dashboards\UpdateDashboardWidgetRequest
// @parity route:PATCH /dashboards/{dashboard}/widgets/{widget}
pub async fn update(
    Authenticated(user): Authenticated<User>,
    dashboard: Dashboard,
    request: Request,
) -> laravel::Result<Redirect> {
    let mut widget: DashboardWidget = request.model("widget").await?;
    authorize_update(&user, &dashboard).await?;
    let body = body(&request)?;
    let mut input = RawInput::default();
    let required = |field: &str| Some(format!("The {field} field is required."));
    let width = size_field(
        &mut input,
        "width",
        body.get("width"),
        required("width"),
        WidgetWidth::from_value,
    );
    let height = size_field(
        &mut input,
        "height",
        body.get("height"),
        required("height"),
        WidgetHeight::from_value,
    );
    let (width, height) = input.validated(width.zip(height))?;

    // A row naming neither kind of widget has no sizes to check (`sizedWidget()` is null).
    if widget.widget_definition_id.is_some() {
        widget.load(DashboardWidget::widget_definition).await?;
    }
    if widget.system_widget.is_some() || widget.widget_definition_id.is_some() {
        check_size(Some((width, height)), |(width, height)| {
            widget.allows_size(width, height)
        })?;
    }

    if (widget.width, widget.height) != (width, height) {
        update!(widget {
            width: width,
            height: height
        })
        .await?;
    }

    Ok(back(&request))
}

/// Removing a widget is cleanup, open to the owner without the paid plan.
// @parity route:DELETE /dashboards/{dashboard}/widgets/{widget}
pub async fn destroy(
    Authenticated(user): Authenticated<User>,
    dashboard: Dashboard,
    request: Request,
) -> laravel::Result<Redirect> {
    let widget: DashboardWidget = request.model("widget").await?;
    user.authorize(DashboardPolicy::remove_widget, &dashboard).await?;

    widget.delete().await?;

    Ok(back(&request))
}

/// `ReorderDashboardWidgetsRequest`: ids left out keep their position.
// @parity form-request:App\Http\Requests\Dashboards\ReorderDashboardWidgetsRequest
// @parity route:PATCH /dashboards/{dashboard}/widgets/reorder
pub async fn reorder(
    Authenticated(user): Authenticated<User>,
    dashboard: Dashboard,
    request: Request,
) -> laravel::Result<Redirect> {
    authorize_update(&user, &dashboard).await?;
    let ids = input::owned_ids(
        &body(&request)?,
        Dashboard::MAX_WIDGETS,
        "dashboard_widgets",
        "dashboard_id",
        dashboard.id,
    )
    .await?;

    laravel::db::transaction(async |_| {
        for (position, id) in ids.iter().enumerate() {
            DashboardWidget::query()
                .filter(DashboardWidget::id.eq(*id) & DashboardWidget::dashboard_id.eq(dashboard.id))
                .update()
                .position(u32::try_from(position)?)
                .await?;
        }

        Ok(())
    })
    .await?;

    Ok(back(&request))
}
