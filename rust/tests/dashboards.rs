//! `App\Models\Dashboard`, `DashboardWidget`, `WidgetDefinition` and `WidgetRevision`.

use app::enums::{SystemWidget, WidgetFrame, WidgetHeight, WidgetOrigin, WidgetWidth};
use app::models::{Dashboard, DashboardWidget, User, WidgetDefinition, WidgetRevision};
use laravel::model::create;
use laravel::testing::prelude::*;
use serde_json::json;

fn keys(json: &serde_json::Value) -> Vec<&str> {
    json.as_object().unwrap().keys().map(String::as_str).collect()
}

#[laravel::test]
async fn dashboards_serialize_as_the_frontend_reads_them(_app: Application) -> laravel::Result<()> {
    let placement = DashboardWidget::factory()
        .system(SystemWidget::Cashflow)
        .create()
        .await?;
    let mut dashboard = Dashboard::find(placement.dashboard_id).await?.unwrap();

    let json = serde_json::to_value(&dashboard)?;
    assert_eq!(
        keys(&json),
        ["id", "user_id", "name", "position", "created_at", "updated_at"]
    );
    assert_eq!(json["position"], 0);

    dashboard.load(Dashboard::widgets).await?;
    let json = serde_json::to_value(&dashboard)?;
    let widget = &json["widgets"][0];
    assert_eq!(
        keys(widget),
        [
            "id",
            "dashboard_id",
            "system_widget",
            "widget_definition_id",
            "position",
            "width",
            "height",
            "config",
            "created_at",
            "updated_at"
        ]
    );
    assert_eq!(widget["system_widget"], "cashflow");
    assert_eq!(widget["width"], "1/1");
    assert_eq!(widget["height"], "m");
    assert_eq!(widget["config"], serde_json::Value::Null);

    Ok(())
}

#[laravel::test]
async fn system_widgets_are_placed_at_their_default_size_and_admit_theirs(_app: Application) -> laravel::Result<()> {
    let placement = DashboardWidget::factory()
        .system(SystemWidget::NetWorth)
        .create()
        .await?;
    assert_eq!(
        (placement.width, placement.height),
        (WidgetWidth::Full, WidgetHeight::Large)
    );
    assert!(placement.allows_size(WidgetWidth::Half, WidgetHeight::Medium));
    assert!(!placement.allows_size(WidgetWidth::OneThird, WidgetHeight::Medium));
    assert!(!placement.allows_size(WidgetWidth::Full, WidgetHeight::Auto));

    let random = DashboardWidget::factory().create().await?;
    let widget = random.system_widget.unwrap();
    assert_eq!((random.width, random.height), widget.default_size());

    assert!(SystemWidget::MonthlySavings.allows_size(WidgetWidth::OneThird, WidgetHeight::Large));
    assert!(!SystemWidget::Cashflow.allows_size(WidgetWidth::Full, WidgetHeight::Large));

    Ok(())
}

#[laravel::test]
async fn widget_definitions_are_created_with_their_first_revision(_app: Application) -> laravel::Result<()> {
    let widget = WidgetDefinition::factory().create().await?;

    assert_eq!(widget.revision, 1);
    assert_eq!(widget.created_via, WidgetOrigin::Mcp);
    assert_eq!(widget.manifest["name"], widget.name.as_str());
    assert_eq!(
        widget.manifest["size"],
        json!({"width": "1/2", "height": "m", "allowed_widths": ["1/2", "1/1"]})
    );

    let revisions = WidgetRevision::query()
        .filter(WidgetRevision::widget_definition_id.eq(widget.id))
        .get()
        .await?;
    assert_eq!(revisions.len(), 1);
    assert_eq!(revisions[0].number, 1);
    assert_eq!(revisions[0].manifest, widget.manifest);
    assert_eq!(revisions[0].source, widget.source);
    assert_eq!(revisions[0].compiled_js, widget.compiled_js);

    let json = serde_json::to_value(WidgetDefinition::find(widget.id).await?.unwrap())?;
    assert_eq!(
        keys(&json),
        [
            "id",
            "user_id",
            "name",
            "manifest",
            "state",
            "source",
            "compiled_js",
            "revision",
            "last_error",
            "last_error_at",
            "created_via",
            "created_at",
            "updated_at"
        ]
    );
    assert_eq!(json["created_via"], "mcp");

    Ok(())
}

#[laravel::test]
async fn widget_definitions_read_their_manifest(_app: Application) -> laravel::Result<()> {
    let widget = WidgetDefinition::factory().create().await?;
    assert_eq!(widget.default_size(), (WidgetWidth::Half, WidgetHeight::Medium));
    assert_eq!(widget.frame(), WidgetFrame::Card);
    assert!(widget.allows_size(WidgetWidth::Full, WidgetHeight::Medium));
    assert!(!widget.allows_size(WidgetWidth::OneThird, WidgetHeight::Medium));
    assert!(!widget.allows_size(WidgetWidth::Half, WidgetHeight::Auto));

    let frameless = WidgetDefinition::factory().frameless().create().await?;
    assert_eq!(frameless.frame(), WidgetFrame::None);

    let growing = WidgetDefinition::factory().auto_height().create().await?;
    assert!(growing.allows_size(WidgetWidth::Half, WidgetHeight::Auto));

    let reading = WidgetDefinition::factory()
        .reading(json!({"labels": {"endpoint": "GET /labels"}}))
        .create()
        .await?;
    assert_eq!(reading.manifest["data"], json!({"labels": {"endpoint": "GET /labels"}}));
    assert_eq!(reading.manifest["name"], reading.name.as_str());
    let first = WidgetRevision::query()
        .filter(WidgetRevision::widget_definition_id.eq(reading.id))
        .first()
        .await?
        .unwrap();
    assert_eq!(first.manifest, reading.manifest);

    Ok(())
}

#[laravel::test]
async fn user_widgets_on_a_dashboard_are_listed_once(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let dashboard = Dashboard::factory().for_(Dashboard::user, &user).create().await?;
    let placed = WidgetDefinition::factory()
        .for_(WidgetDefinition::user, &user)
        .create()
        .await?;
    let elsewhere = WidgetDefinition::factory()
        .for_(WidgetDefinition::user, &user)
        .create()
        .await?;

    for position in 0..2_u32 {
        create!(DashboardWidget {
            dashboard: &dashboard,
            widget_definition: &placed,
            position: position,
            width: WidgetWidth::Half,
            height: WidgetHeight::Medium,
        })
        .await?;
    }
    DashboardWidget::factory()
        .for_(DashboardWidget::dashboard, &dashboard)
        .system(SystemWidget::TopLabels)
        .create()
        .await?;

    let on_dashboard: Vec<_> = WidgetDefinition::query()
        .filter(WidgetDefinition::on_dashboard(&dashboard))
        .pluck(WidgetDefinition::id)
        .await?;
    assert_eq!(on_dashboard, [placed.id]);
    assert_ne!(placed.id, elsewhere.id);

    let mut placement = DashboardWidget::query()
        .filter(DashboardWidget::widget_definition_id.eq(placed.id))
        .first()
        .await?
        .unwrap();
    placement.load(DashboardWidget::widget_definition).await?;
    assert!(placement.allows_size(WidgetWidth::Full, WidgetHeight::Medium));
    assert!(!placement.allows_size(WidgetWidth::OneThird, WidgetHeight::Medium));

    Ok(())
}

#[laravel::test]
async fn empty_json_objects_serialize_as_lists(_app: Application) -> laravel::Result<()> {
    let mut widget = WidgetDefinition::factory().reading(json!({})).create().await?;
    laravel::model::update!(widget { state: Some(json!({})) }).await?;
    let placement =
        create!(DashboardWidget::factory() { widget_definition: &widget, config: Some(json!({"filters": {}})) })
            .await?;

    let json = serde_json::to_value(WidgetDefinition::find(widget.id).await?.unwrap())?;
    assert_eq!(json["state"], json!([]));
    assert_eq!(json["manifest"]["data"], json!([]));
    assert_eq!(json["manifest"]["name"], widget.name.as_str());
    let json = serde_json::to_value(DashboardWidget::find(placement.id).await?.unwrap())?;
    assert_eq!(json["config"], json!({"filters": []}));

    Ok(())
}
