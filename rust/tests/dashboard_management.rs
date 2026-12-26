//! `DashboardManagementController`, `DefaultDashboardController`, `DashboardWidgetController` and
//! `DashboardService`, ported from `tests/Feature/Dashboards/DashboardManagementTest.php`. The
//! routes' portable tests run against this app from the PHP suite; these cover what they don't
//! reach.

use crate::support::logs::Logs;
use app::enums::{SystemWidget, WidgetHeight, WidgetOrigin, WidgetWidth};
use app::models::{Dashboard, DashboardWidget, User, WidgetDefinition};
use app::services::dashboards::custom;
use app::services::widgets::definitions;
use laravel::db;
use laravel::model::create;
use laravel::testing::prelude::*;
use serde_json::json;

async fn owner() -> laravel::Result<User> {
    create!(User::factory().onboarded() {}).await
}

#[laravel::test]
async fn deleting_the_account_takes_its_dashboards_and_widgets(_app: Application) -> laravel::Result<()> {
    let user = owner().await?;
    let dashboard = create!(Dashboard::factory() { user_id: user.id }).await?;
    let widget = create!(DashboardWidget::factory() { dashboard_id: dashboard.id }).await?;
    User::query()
        .filter(User::id.eq(user.id))
        .update()
        .default_dashboard_id(Some(dashboard.id))
        .await?;

    db::table("users")
        .filter(db::col("id").eq(user.id.to_string()))
        .delete()
        .await?;

    assert!(Dashboard::find(dashboard.id).await?.is_none());
    assert!(DashboardWidget::find(widget.id).await?.is_none());

    Ok(())
}

#[laravel::test]
async fn a_new_dashboard_goes_after_the_others_and_the_first_at_one(_app: Application) -> laravel::Result<()> {
    let user = owner().await?;

    let first = custom::create(&user, "Spending", WidgetOrigin::Mcp).await?;
    create!(Dashboard::factory() { user_id: user.id, position: 7_u32 }).await?;
    let next = custom::create(&user, "Home", WidgetOrigin::Web).await?;

    assert_eq!(first.position, 1);
    assert_eq!(next.position, 8);

    Ok(())
}

#[laravel::test]
async fn a_user_keeps_at_most_twenty_dashboards(_app: Application) -> laravel::Result<()> {
    let user = owner().await?;
    for _ in 0..Dashboard::MAX_PER_USER {
        create!(Dashboard::factory() { user_id: user.id }).await?;
    }

    let refused = custom::create(&user, "One too many", WidgetOrigin::Mcp).await;

    assert!(refused.is_err());
    assert_eq!(
        Dashboard::query()
            .filter(Dashboard::user_id.eq(user.id))
            .count()
            .await?,
        20
    );

    Ok(())
}

#[laravel::test]
async fn a_user_widget_is_placed_at_its_default_size_or_refused_one_it_does_not_admit(
    _app: Application,
) -> laravel::Result<()> {
    let user = owner().await?;
    let dashboard = create!(Dashboard::factory() { user_id: user.id }).await?;
    let widget = create!(WidgetDefinition::factory() { user_id: user.id }).await?;

    let placed = definitions::place(&dashboard, &widget, None).await?.expect("placed");
    assert_eq!((placed.width, placed.height), (WidgetWidth::Half, WidgetHeight::Medium));
    assert_eq!(placed.position, 1);

    let refused = definitions::place(&dashboard, &widget, Some((WidgetWidth::OneThird, WidgetHeight::Medium)))
        .await?
        .expect_err("refused");
    assert_eq!(
        refused.into_validation("widget_definition_id").errors()["widget_definition_id"],
        [
            "size: The widget does not admit the size 1/3 × m. Use one of the sizes its manifest lists in size.allowed_widths and size.allowed_heights."
        ]
    );

    let stranger = create!(Dashboard::factory() {}).await?;
    let foreign = definitions::place(&stranger, &widget, None)
        .await?
        .expect_err("not theirs");
    assert_eq!(foreign.errors[0].path, "widget");

    Ok(())
}

#[laravel::test]
async fn a_full_dashboard_takes_no_more_user_widgets(_app: Application) -> laravel::Result<()> {
    let user = owner().await?;
    let dashboard = create!(Dashboard::factory() { user_id: user.id }).await?;
    let widget = create!(WidgetDefinition::factory() { user_id: user.id }).await?;
    for _ in 0..Dashboard::MAX_WIDGETS {
        create!(DashboardWidget::factory() {
            dashboard_id: dashboard.id,
            system_widget: None::<SystemWidget>,
            widget_definition_id: widget.id,
        })
        .await?;
    }

    let refused = definitions::place(&dashboard, &widget, None).await?.expect_err("full");

    assert_eq!(refused.errors[0].path, "dashboard");

    Ok(())
}

#[laravel::test]
async fn a_new_dashboard_logs_where_it_was_created_from_and_never_its_name(_app: Application) -> laravel::Result<()> {
    for (origin, source) in [(WidgetOrigin::Web, "web"), (WidgetOrigin::Mcp, "mcp")] {
        let user = owner().await?;
        let logs = Logs::capture();

        custom::create(&user, "My secret plans", origin).await?;

        assert_eq!(logs.infos("Custom dashboard created"), [json!({ "source": source })]);
    }

    Ok(())
}
