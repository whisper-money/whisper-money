//! `App\Services\Dashboards\DashboardService`: the user's own dashboards, created from the web app
//! and through MCP (`create_dashboard`). Who may create one is the callers' job (`DashboardPolicy`).

use laravel::model::create;
use laravel::validation::invalid;

use crate::enums::WidgetOrigin;
use crate::locale::translate;
use crate::models::{Dashboard, User};

/// A new dashboard named `name`, after the user's others, created from `origin`.
///
/// # Errors
///
/// Fails, as a `422` on `name`, when the user already keeps [`Dashboard::MAX_PER_USER`]; and when
/// the database can't be written.
pub async fn create(user: &User, name: &str, origin: WidgetOrigin) -> laravel::Result<Dashboard> {
    let owned = Dashboard::query().filter(Dashboard::user_id.eq(user.id));
    if usize::try_from(owned.clone().count().await?)? >= Dashboard::MAX_PER_USER {
        invalid!(name => translate("You can have up to :count dashboards.")
            .replace(":count", &Dashboard::MAX_PER_USER.to_string()));
    }

    let last: Option<i64> = owned.max(Dashboard::position).await?;
    let dashboard = create!(Dashboard {
        user_id: user.id,
        name: name,
        position: u32::try_from(last.unwrap_or(0) + 1)?,
    })
    .await?;

    // A count for the feature's metrics: where it came from, never its name.
    tracing::info!(source = origin.as_str(), "Custom dashboard created");

    Ok(dashboard)
}
