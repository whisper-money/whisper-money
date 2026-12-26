//! `App\Http\Controllers\Dashboards\DashboardWidgetController`: places widgets on a dashboard (the
//! system's and the user's own), removes them, orders them and sizes them. The `{widget}` binding
//! is scoped to its `{dashboard}`, so a widget of another dashboard is a 404.

use laravel::model::update;
use laravel::prelude::*;
use serde_json::Value;

use super::form::{self, body, invalid};
use super::management::authorize_update;
use crate::enums::{SystemWidget, WidgetHeight, WidgetWidth};
use crate::http::redirects::back;
use crate::locale::translate;
use crate::models::{Dashboard, DashboardPolicy, DashboardWidget, User, WidgetDefinition};
use crate::rules::{RawInput, filled, laravel_uuid};
use crate::services::widgets::definitions;

type Size = (WidgetWidth, WidgetHeight);

/// The widget `StoreDashboardWidgetRequest` asks for, once valid: a system one or the user's own.
enum RequestedWidget {
    System(SystemWidget),
    Definition(Box<WidgetDefinition>),
}

impl RequestedWidget {
    fn allows_size(&self, (width, height): Size) -> bool {
        match self {
            Self::System(widget) => widget.allows_size(width, height),
            Self::Definition(widget) => widget.allows_size(width, height),
        }
    }
}

/// A size field: required when `required_message` says why (Laravel stops at that failure), then
/// one of the enum's values when sent at all.
fn size_field<T>(
    input: &mut RawInput,
    field: &str,
    value: Option<&Value>,
    required_message: Option<String>,
    from_value: impl Fn(&str) -> Option<T>,
) -> Option<T> {
    if let Some(message) = required_message.filter(|_| !filled(value)) {
        input.reject(field, &message);
        return None;
    }
    let parsed = value?.as_str().and_then(from_value);
    if parsed.is_none() {
        input.reject(field, &format!("The selected {field} is invalid."));
    }

    parsed
}

/// `ValidatesWidgetSize`: a widget admits only some of the six sizes.
fn admitted(allowed: bool) -> laravel::Result<()> {
    if allowed {
        Ok(())
    } else {
        Err(invalid(
            "width",
            &translate("This widget is not available in that size."),
        ))
    }
}

/// `StoreDashboardWidgetRequest::rules()`: the system widget asked for, if any, and the size.
async fn validated_shape(user: &User, body: &Value) -> laravel::Result<(Option<SystemWidget>, Option<Size>)> {
    let (system, definition) = (body.get("system_widget"), body.get("widget_definition_id"));
    let neither = !filled(system) && !filled(definition);
    let mut input = RawInput::default();

    let mut system_widget = None;
    if neither {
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

    if neither {
        input.reject(
            "widget_definition_id",
            "The widget definition id field is required when system widget is not present.",
        );
    } else if let Some(value) = definition {
        // Laravel skips `exists` on a field that already failed a rule.
        let id = value.as_str().filter(|id| laravel_uuid(id).is_some());
        match id {
            None => input.reject(
                "widget_definition_id",
                "The widget definition id field must be a valid UUID.",
            ),
            Some(id) if !form::exists("widget_definitions", "user_id", user.id, id).await? => {
                input.reject("widget_definition_id", "The selected widget definition id is invalid.");
            }
            Some(_) => {}
        }
    }

    let required_with = |field: &str, other: &str| {
        filled(body.get(other)).then(|| format!("The {field} field is required when {other} is present."))
    };
    let width = size_field(
        &mut input,
        "width",
        body.get("width"),
        required_with("width", "height"),
        WidgetWidth::from_value,
    );
    let height = size_field(
        &mut input,
        "height",
        body.get("height"),
        required_with("height", "width"),
        WidgetHeight::from_value,
    );
    input.validated(Some(()))?;

    Ok((system_widget, width.zip(height)))
}

/// `StoreDashboardWidgetRequest`: a system widget (`system_widget`) or one of the user's own
/// (`widget_definition_id`), at a size it admits or, without one, at its default size. Each system
/// widget once per dashboard, and no more than [`Dashboard::MAX_WIDGETS`].
// @parity form-request:App\Http\Requests\Dashboards\StoreDashboardWidgetRequest
async fn validated_placement(
    user: &User,
    dashboard: &Dashboard,
    body: &Value,
) -> laravel::Result<(RequestedWidget, Option<Size>)> {
    let (system_widget, size) = validated_shape(user, body).await?;

    // `after()`: each check only once the rules pass, and the first that fails is the answer.
    if definitions::widget_count(dashboard).await? >= Dashboard::MAX_WIDGETS {
        let message = translate("A dashboard holds at most :count widgets.")
            .replace(":count", &Dashboard::MAX_WIDGETS.to_string());
        return Err(invalid("dashboard", &message));
    }

    let definition_id = body
        .get("widget_definition_id")
        .filter(|value| filled(Some(value)))
        .and_then(Value::as_str)
        .and_then(laravel_uuid);
    let requested = match definition_id {
        Some(id) => RequestedWidget::Definition(Box::new(WidgetDefinition::find(id).await?.or_abort(404)?)),
        None => RequestedWidget::System(system_widget.or_abort(500)?),
    };

    if let RequestedWidget::System(widget) = requested {
        let placed = DashboardWidget::query()
            .filter(DashboardWidget::dashboard_id.eq(dashboard.id) & DashboardWidget::system_widget.eq(widget))
            .exists()
            .await?;
        if placed {
            return Err(invalid(
                "system_widget",
                &translate("This widget is already on the dashboard."),
            ));
        }
    }

    if let Some(size) = size {
        admitted(requested.allows_size(size))?;
    }

    Ok((requested, size))
}

/// Places a widget after the dashboard's others.
// @parity route:POST /dashboards/{dashboard}/widgets
pub async fn store(
    Authenticated(user): Authenticated<User>,
    dashboard: Dashboard,
    request: Request,
) -> laravel::Result<Redirect> {
    authorize_update(&user, &dashboard).await?;
    let (requested, size) = validated_placement(&user, &dashboard, &body(&request)?).await?;

    match requested {
        RequestedWidget::Definition(widget) => {
            if let Err(invalid) = definitions::place(&dashboard, &widget, size).await? {
                return Err(invalid.into_validation("widget_definition_id").into());
            }
        }
        RequestedWidget::System(widget) => {
            let size = size.unwrap_or_else(|| widget.default_size());
            definitions::insert_placement(&dashboard, Some(widget), None, size).await?;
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
        admitted(widget.allows_size(width, height))?;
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
    let ids = form::owned_ids(
        &body(&request)?,
        Dashboard::MAX_WIDGETS,
        "dashboard_widgets",
        "dashboard_id",
        dashboard.id,
    )
    .await?;

    form::set_positions(ids, async |id, position| {
        DashboardWidget::query()
            .filter(DashboardWidget::id.eq(id) & DashboardWidget::dashboard_id.eq(dashboard.id))
            .update()
            .position(position)
            .await?;

        Ok(())
    })
    .await?;

    Ok(back(&request))
}
