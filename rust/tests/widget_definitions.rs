//! `App\Services\Widgets\WidgetDefinitionService` and the state a manifest declares, ported from
//! `tests/Feature/Widgets/WidgetDefinitionServiceTest.php` and `WidgetStateTest.php`; and the
//! measures of `tests/Unit/Widgets/WidgetCellSizeTest.php`. `widget_revisions.rs` has the reverts.

use crate::support::{bun, bun_accepting_everything, widget_sources};
use app::enums::{WidgetHeight, WidgetOrigin, WidgetWidth};
use app::models::{Dashboard, DashboardWidget, User, WidgetDefinition, WidgetRevision};
use app::services::widgets::renderer::PHONE_CELL_WIDTH;
use app::services::widgets::{InvalidWidget, definitions, state};
use laravel::db;
use laravel::model::create;
use laravel::process;
use laravel::testing::prelude::*;
use serde_json::{Map, Value, json};

const SOURCE: &str = "export default function Widget() { return <div />; }";

fn manifest() -> Value {
    json!({
        "name": "Groceries by month",
        "size": { "width": "1/2", "height": "m", "allowed_widths": ["1/2", "1/1"] },
        "data": { "groceries": { "endpoint": "GET /transactions", "params": { "from": "{{range.from}}" }, "paginate": "all" } },
    })
}

fn declaring(state: Value) -> Value {
    let mut manifest = manifest();
    manifest["state"] = state;

    manifest
}

async fn saved(manifest: &Value) -> laravel::Result<WidgetDefinition> {
    let user = User::factory().create().await?;

    Ok(definitions::create(&user, manifest, SOURCE, WidgetOrigin::Mcp)
        .await?
        .expect("a valid widget"))
}

async fn rejection_of(manifest: &Value, source: &str) -> laravel::Result<InvalidWidget> {
    let user = User::factory().create().await?;
    let invalid = definitions::create(&user, manifest, source, WidgetOrigin::Mcp)
        .await?
        .expect_err("an invalid widget");
    let kept = WidgetDefinition::query()
        .filter(WidgetDefinition::user_id.eq(user.id))
        .count()
        .await?;
    assert_eq!(kept, 0);

    Ok(invalid)
}

async fn dashboard_of(widget: &WidgetDefinition) -> laravel::Result<Dashboard> {
    create!(Dashboard::factory() { user_id: widget.user_id }).await
}

#[laravel::test]
async fn every_kind_of_sandbox_evasion_is_rejected_with_the_place_and_a_reason(
    _app: Application,
) -> laravel::Result<()> {
    let recorded = widget_sources();
    let _bun = process::fake().with("*", bun(&recorded["compiled"]));
    let place = regex::Regex::new(r"^source:\d+:\d+$").expect("a pattern");
    let evasions: Vec<(&String, &Value)> = recorded["sources"]
        .as_object()
        .expect("the sources")
        .iter()
        .filter(|(name, _)| name.starts_with("evasion: "))
        .collect();
    assert_eq!(evasions.len(), 19);

    for (name, evasion) in evasions {
        let source = evasion["source"].as_str().expect("a source");
        let errors = rejection_of(&manifest(), source).await?.errors;

        assert!(!errors.is_empty(), "{name}");
        assert!(place.is_match(&errors[0].path), "{name}: {}", errors[0].path);
        let messages: Vec<&str> = errors.iter().map(|error| error.message.as_str()).collect();
        let fragment = evasion["fragment"].as_str().expect("a fragment");
        assert!(messages.join("\n").contains(fragment), "{name}: {messages:?}");
    }

    Ok(())
}

#[laravel::test]
async fn a_manifest_that_reads_an_unregistered_endpoint_or_writes_is_not_saved(
    _app: Application,
) -> laravel::Result<()> {
    let _bun = bun_accepting_everything();

    for (endpoint, fragment) in [
        ("GET /users", "is not available to widgets"),
        ("POST /transactions", "only GET endpoints"),
        ("DELETE /accounts/{account}", "only GET endpoints"),
    ] {
        let mut manifest = manifest();
        manifest["data"] = json!({ "rows": { "endpoint": endpoint } });
        let errors = rejection_of(&manifest, SOURCE).await?.errors;

        assert_eq!(errors.len(), 1, "{endpoint}: {errors:?}");
        assert_eq!(errors[0].path, "manifest.data.rows.endpoint");
        assert_eq!(errors[0].hint, None);
        assert!(errors[0].message.contains(fragment), "{endpoint}: {errors:?}");
    }

    Ok(())
}

#[laravel::test]
async fn a_change_is_a_new_revision_and_clears_the_error_the_old_code_raised(_app: Application) -> laravel::Result<()> {
    let _bun = bun_accepting_everything();
    let widget = saved(&manifest()).await?;
    let error = Map::from_iter([
        ("phase".to_owned(), json!("render")),
        ("message".to_owned(), json!("boom")),
    ]);
    assert!(definitions::record_error(&widget, 1, error).await?);
    let widget = WidgetDefinition::find(widget.id).await?.expect("the widget");
    assert!(widget.last_error.is_some());

    let mut renamed = manifest();
    renamed["name"] = json!("Net worth");
    let source = "export default function NetWorth() { return <div />; }";
    let updated = definitions::update(&widget, &renamed, source, WidgetOrigin::Web)
        .await?
        .expect("a valid change");

    assert_eq!(updated.revision, 2);
    assert_eq!(updated.name, "Net worth");
    assert_eq!(updated.source, source);
    assert_eq!(updated.last_error, None);
    assert_eq!(updated.last_error_at, None);
    let origins = WidgetRevision::query()
        .filter(WidgetRevision::widget_definition_id.eq(widget.id))
        .order_by(WidgetRevision::number)
        .pluck(WidgetRevision::created_via)
        .await?;
    assert_eq!(origins, [WidgetOrigin::Mcp, WidgetOrigin::Web]);

    Ok(())
}

#[laravel::test]
async fn a_user_keeps_at_most_a_hundred_widgets(_app: Application) -> laravel::Result<()> {
    let _bun = bun_accepting_everything();
    let user = User::factory().create().await?;
    WidgetDefinition::factory()
        .for_(WidgetDefinition::user, &user)
        .count(WidgetDefinition::MAX_PER_USER)
        .create()
        .await?;

    let invalid = definitions::create(&user, &manifest(), SOURCE, WidgetOrigin::Mcp)
        .await?
        .expect_err("one too many");

    assert_eq!(invalid.errors[0].path, "widget");
    let kept = WidgetDefinition::query()
        .filter(WidgetDefinition::user_id.eq(user.id))
        .count()
        .await?;
    assert_eq!(usize::try_from(kept)?, WidgetDefinition::MAX_PER_USER);

    Ok(())
}

#[laravel::test]
async fn a_widget_is_not_placed_at_another_size_on_anothers_dashboard_or_on_a_full_one(
    _app: Application,
) -> laravel::Result<()> {
    let widget = WidgetDefinition::factory().create().await?;
    let own = dashboard_of(&widget).await?;
    let anothers = Dashboard::factory().create().await?;
    let full = dashboard_of(&widget).await?;
    for _ in 0..Dashboard::MAX_WIDGETS {
        definitions::insert_placement(&full, None, Some(widget.id), widget.default_size()).await?;
    }

    for (dashboard, size, path) in [
        (&own, Some((WidgetWidth::OneThird, WidgetHeight::Medium)), "size"),
        (&anothers, None, "widget"),
        (&full, None, "dashboard"),
    ] {
        let placed = definitions::widget_count(dashboard).await?;
        let invalid = definitions::place(dashboard, &widget, size)
            .await?
            .expect_err("a refusal");

        assert_eq!(invalid.errors[0].path, path);
        assert_eq!(definitions::widget_count(dashboard).await?, placed, "{path}");
    }

    Ok(())
}

#[laravel::test]
async fn a_deleted_widget_is_taken_off_every_dashboard(_app: Application) -> laravel::Result<()> {
    let widget = WidgetDefinition::factory().create().await?;
    let id = widget.id;
    let mut placements = Vec::new();
    for _ in 0..2 {
        let dashboard = dashboard_of(&widget).await?;
        let placement = definitions::place(&dashboard, &widget, None).await?.expect("a place");
        placements.push(placement.id);
    }

    widget.delete().await?;

    for placement in placements {
        assert!(DashboardWidget::find(placement).await?.is_none());
    }
    let revisions = WidgetRevision::query()
        .filter(WidgetRevision::widget_definition_id.eq(id))
        .count()
        .await?;
    assert_eq!(revisions, 0);

    Ok(())
}

#[laravel::test]
async fn deleting_the_account_deletes_its_widgets_and_dashboards_and_no_others(
    _app: Application,
) -> laravel::Result<()> {
    let widget = WidgetDefinition::factory().create().await?;
    let dashboard = dashboard_of(&widget).await?;
    definitions::place(&dashboard, &widget, None).await?.expect("a place");
    let other = WidgetDefinition::factory().create().await?;
    let mut user = User::find(widget.user_id).await?.expect("the user");

    user.mark_as_deleted().await?;

    assert!(WidgetDefinition::find(widget.id).await?.is_none());
    assert!(Dashboard::find(dashboard.id).await?.is_none());
    assert!(WidgetDefinition::find(other.id).await?.is_some());

    Ok(())
}

#[laravel::test]
async fn a_widget_goes_with_its_users_row(_app: Application) -> laravel::Result<()> {
    let widget = WidgetDefinition::factory().create().await?;

    db::table("users")
        .filter(db::col("id").eq(widget.user_id.to_string()))
        .delete()
        .await?;

    assert!(WidgetDefinition::find(widget.id).await?.is_none());

    Ok(())
}

#[laravel::test]
async fn a_new_manifest_keeps_the_state_it_still_accepts_and_drops_the_rest(_app: Application) -> laravel::Result<()> {
    let _bun = bun_accepting_everything();
    let widget = saved(&declaring(json!({
        "expectedRent": { "type": "record", "of": "number", "default": {} },
        "skippedMonths": { "type": "array", "of": "string", "default": [] },
        "note": { "type": "string" },
    })))
    .await?;
    let widget = state::set_state(
        widget.id,
        vec![
            ("skippedMonths".to_owned(), json!(["2026-08"])),
            ("note".to_owned(), json!("hi")),
            ("expectedRent".to_owned(), json!({ "2026-11": 950 })),
        ],
    )
    .await?
    .expect("values it declares");
    assert_eq!(widget.state.as_ref().and_then(Value::as_object).map(Map::len), Some(3));

    // `expectedRent` retyped: the stored record is no longer a list of numbers.
    let retyped = declaring(json!({
        "skippedMonths": { "type": "array", "of": "string" },
        "expectedRent": { "type": "array", "of": "number" },
    }));
    let updated = definitions::update(&widget, &retyped, SOURCE, WidgetOrigin::Mcp)
        .await?
        .expect("a valid change");

    let stored = updated.state.as_ref().and_then(Value::as_object).expect("a state");
    assert_eq!(stored.keys().collect::<Vec<_>>(), ["skippedMonths"]);
    assert_eq!(
        Value::Object(updated.state_values()),
        json!({ "skippedMonths": ["2026-08"], "expectedRent": [] })
    );

    Ok(())
}

#[laravel::test]
async fn state_declarations_the_widget_could_not_keep_are_refused(_app: Application) -> laravel::Result<()> {
    let _bun = bun_accepting_everything();

    for (declarations, path) in [
        (json!({ "a": { "type": "date" } }), "manifest.state.a.type"),
        (json!({ "a": { "type": "array" } }), "manifest.state.a.of"),
        (
            json!({ "a": { "type": "string", "of": "string" } }),
            "manifest.state.a.of",
        ),
        (
            json!({ "a": { "type": "record", "of": "array" } }),
            "manifest.state.a.of",
        ),
        (
            json!({ "a": { "type": "number", "default": "1" } }),
            "manifest.state.a.default",
        ),
        (json!({ "my-key": { "type": "string" } }), "manifest.state.my-key"),
        (json!({ "a": { "type": "string", "min": 1 } }), "manifest.state.a"),
        (
            json!({ "a": { "type": "string", "default": "x".repeat(state::MAX_BYTES) } }),
            "manifest.state",
        ),
    ] {
        let errors = rejection_of(&declaring(declarations), SOURCE).await?.errors;
        let paths: Vec<&str> = errors.iter().map(|error| error.path.as_str()).collect();

        assert!(paths.contains(&path), "{path}: {paths:?}");
    }

    Ok(())
}

#[laravel::test]
async fn every_state_type_has_a_default_when_the_manifest_declares_none(_app: Application) -> laravel::Result<()> {
    let _bun = bun_accepting_everything();

    let widget = saved(&declaring(json!({
        "note": { "type": "string" },
        "rent": { "type": "number" },
        "paid": { "type": "boolean" },
        "months": { "type": "array", "of": "string" },
        "byMonth": { "type": "record", "of": "number" },
    })))
    .await?;

    assert_eq!(
        Value::Object(widget.state_values()),
        json!({ "note": "", "rent": 0, "paid": false, "months": [], "byMonth": {} })
    );

    Ok(())
}

/// The renderer's cells are worked out from the measures of the stylesheet and the grid's classes:
/// a change to the dashboard's layout fails here until the renderer follows.
#[test]
fn the_cells_drawn_come_from_the_measures_the_dashboard_is_laid_out_with() {
    let source = |path: &str| {
        let path = format!("{}/../{path}", env!("CARGO_MANIFEST_DIR"));
        std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{path}: {error}"))
    };

    assert_eq!(PHONE_CELL_WIDTH, 342);
    for (path, fragments) in [
        ("resources/css/theme.css", &["--container-page: 80rem;"][..]),
        (
            "resources/js/pages/dashboard.tsx",
            &["<div className=\"space-y-6 p-6\">"],
        ),
        (
            "resources/js/components/dashboard/custom-dashboards/grid-layout.ts",
            &[
                "'@container grid grid-cols-12 grid-flow-dense auto-rows-auto gap-6'",
                "'1/3': 'col-span-12 @2xl:col-span-6 @4xl:col-span-4'",
                "'1/2': 'col-span-12 @2xl:col-span-6'",
                "m: 'min-h-64 @2xl:contain-size'",
                "l: 'min-h-[33.5rem] @2xl:contain-size'",
            ],
        ),
        // A 390px phone is under the mobile breakpoint, and its 342px grid under @2xl (42rem):
        // every widget spans the row and grows.
        ("resources/js/hooks/use-mobile.tsx", &["const MOBILE_BREAKPOINT = 768;"]),
        (
            "resources/js/widgets/runtime/user-widget-frame.tsx",
            &["isCompact: isMobile || size.width === '1/3'"],
        ),
    ] {
        let text = source(path);
        for fragment in fragments {
            assert!(text.contains(fragment), "{path}: {fragment}");
        }
    }
}
