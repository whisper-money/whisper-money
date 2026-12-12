//! `App\Http\Controllers\Dashboards\DashboardManagementController` and
//! `DefaultDashboardController`: the user's own dashboards, created, renamed, deleted and ordered,
//! and the one the app opens on. The page that draws them is [`super::show`].

use laravel::model::update;
use laravel::prelude::*;
use serde_json::Value;

use super::input::{self, body};
use crate::enums::WidgetOrigin;
use crate::http::redirects::back;
use crate::models::{Dashboard, DashboardPolicy, User};
use crate::rules::RawInput;
use crate::services::dashboards::custom;

/// What a form request answers when its `authorize()` is false.
pub(super) fn unauthorized() -> laravel::Error {
    laravel::abort_with(403, "This action is unauthorized.")
}

/// `StoreDashboardRequest` and `UpdateDashboardRequest`'s rules: the name.
// @parity form-request:App\Http\Requests\Dashboards\StoreDashboardRequest
// @parity form-request:App\Http\Requests\Dashboards\UpdateDashboardRequest
fn validated_name(body: &Value) -> laravel::Result<String> {
    let mut input = RawInput::default();
    let name = input::dashboard_name(&mut input, body);

    Ok(input.validated(name)?)
}

/// `AuthorizesDashboardUpdate`: only the owner on the paid plan changes a dashboard, refused before
/// any message about a dashboard that is not theirs.
pub(super) async fn authorize_update(user: &User, dashboard: &Dashboard) -> laravel::Result<()> {
    if user.can(DashboardPolicy::update, dashboard).await? {
        Ok(())
    } else {
        Err(unauthorized())
    }
}

/// Creates a dashboard after the user's others and opens it.
// @parity route:POST /dashboards
pub async fn store(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Redirect> {
    if !user.can(DashboardPolicy::create, ()).await? {
        return Err(unauthorized());
    }
    let name = validated_name(&body(&request)?)?;

    let dashboard = custom::create(&user, &name, WidgetOrigin::Web).await?;

    Ok(Redirect::to(laravel::url::to(&format!(
        "/dashboard?dashboard={}",
        dashboard.id
    ))))
}

// @parity route:PATCH /dashboards/{dashboard}
pub async fn update(
    Authenticated(user): Authenticated<User>,
    mut dashboard: Dashboard,
    request: Request,
) -> laravel::Result<Redirect> {
    authorize_update(&user, &dashboard).await?;
    let name = validated_name(&body(&request)?)?;

    if dashboard.name != name {
        update!(dashboard { name: name }).await?;
    }

    Ok(back(&request))
}

/// Deleting the default dashboard sends the user back to the system one: the foreign key nulls
/// `users.default_dashboard_id`, and takes the dashboard's widgets with it.
// @parity route:DELETE /dashboards/{dashboard}
pub async fn destroy(Authenticated(user): Authenticated<User>, dashboard: Dashboard) -> laravel::Result<Redirect> {
    user.authorize(DashboardPolicy::delete, &dashboard).await?;

    dashboard.delete().await?;

    Ok(Redirect::to(laravel::url::to("/dashboard")))
}

/// `ReorderDashboardsRequest`: ordering is editing, so it needs the paid plan like a rename. Ids
/// left out keep their position.
// @parity form-request:App\Http\Requests\Dashboards\ReorderDashboardsRequest
// @parity route:PATCH /dashboards/reorder
pub async fn reorder(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Redirect> {
    if !user.can(DashboardPolicy::create, ()).await? {
        return Err(unauthorized());
    }
    let ids = input::owned_ids(
        &body(&request)?,
        Dashboard::MAX_PER_USER,
        "dashboards",
        "user_id",
        user.id,
    )
    .await?;

    laravel::db::transaction(async |_| {
        for (position, id) in ids.iter().enumerate() {
            Dashboard::query()
                .filter(Dashboard::id.eq(*id) & Dashboard::user_id.eq(user.id))
                .update()
                .position(u32::try_from(position)?)
                .await?;
        }

        Ok(())
    })
    .await?;

    Ok(back(&request))
}

/// `UpdateDefaultDashboardRequest`: one of the user's dashboards, or null for the system one.
// @parity form-request:App\Http\Requests\Dashboards\UpdateDefaultDashboardRequest
// @parity route:PUT /dashboards/default
pub async fn update_default(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Redirect> {
    let body = body(&request)?;
    let mut input = RawInput::default();
    let dashboard_id = match body.get("dashboard_id") {
        None => {
            input.reject("dashboard_id", "The dashboard id field must be present.");
            None
        }
        Some(Value::Null) => Some(None),
        Some(value) => {
            // Laravel skips `exists` on a field that already failed a rule.
            if !value.is_string() {
                input.reject("dashboard_id", "The dashboard id field must be a string.");
            } else if !input::exists("dashboards", "user_id", user.id, value.as_str().unwrap_or_default()).await? {
                input.reject("dashboard_id", "The selected dashboard id is invalid.");
            }
            Some(value.as_str().and_then(|id| id.parse().ok()))
        }
    };
    let dashboard_id = input.validated(dashboard_id)?;

    if user.default_dashboard_id != dashboard_id {
        User::query()
            .filter(User::id.eq(user.id))
            .update()
            .default_dashboard_id(dashboard_id)
            .await?;
    }

    Ok(back(&request))
}
