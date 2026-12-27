//! Going back to an earlier revision of a user widget, with Bun faked: what is kept, and what the
//! user reads when the compiler fails.

use crate::support::bun_accepting_everything;
use crate::support::logs::Logs;
use app::enums::WidgetOrigin;
use app::models::{WidgetDefinition, WidgetRevision};
use app::services::widgets::definitions;
use laravel::process;
use laravel::testing::prelude::*;
use serde_json::json;

#[laravel::test]
async fn reverting_keeps_only_the_newest_revisions(_app: Application) -> laravel::Result<()> {
    let _bun = bun_accepting_everything();
    let widget = WidgetDefinition::factory().create().await?;
    let kept = u32::try_from(WidgetRevision::MAX_KEPT)?;
    WidgetRevision::factory()
        .count(WidgetRevision::MAX_KEPT - 1)
        .for_(WidgetRevision::widget_definition, &widget)
        .sequence(|revision, _, index| revision.number(u32::try_from(index).expect("an index") + 2))
        .create()
        .await?;
    let mut widget = widget;
    laravel::model::update!(widget { revision: kept }).await?;

    let reverted = definitions::revert(&widget, 1, WidgetOrigin::Mcp)
        .await?
        .expect("a revert");

    let numbers = WidgetRevision::query()
        .filter(WidgetRevision::widget_definition_id.eq(widget.id))
        .order_by(WidgetRevision::number)
        .pluck(WidgetRevision::number)
        .await?;
    assert_eq!(reverted.revision, kept + 1);
    assert_eq!(numbers.first(), Some(&2));
    assert_eq!(numbers.last(), Some(&(kept + 1)));
    assert_eq!(numbers.len(), WidgetRevision::MAX_KEPT);

    Ok(())
}

#[laravel::test]
async fn a_compiler_that_times_out_or_crashes_is_one_error_the_user_can_act_on(
    _app: Application,
) -> laravel::Result<()> {
    let widget = WidgetDefinition::factory().create().await?;

    let _bun = process::fake().with("*", process::result().timed_out());
    let invalid = definitions::revert(&widget, 1, WidgetOrigin::Web)
        .await?
        .expect_err("a timeout");
    assert_eq!(invalid.errors.len(), 1);
    assert_eq!(invalid.errors[0].path, "source:1:1");
    assert_eq!(
        invalid.errors[0].message,
        "Compiling the widget took longer than 10s. Simplify the component and try again."
    );

    let _bun = process::fake().with("*", process::result().output("Segmentation fault").exit_code(139));
    let invalid = definitions::revert(&widget, 1, WidgetOrigin::Web)
        .await?
        .expect_err("a crash");
    assert_eq!(
        invalid.errors[0].message,
        "The widget could not be compiled because of an error on our side. Try again in a moment."
    );
    assert_eq!(
        WidgetDefinition::find(widget.id).await?.expect("the widget").revision,
        1
    );

    Ok(())
}

#[laravel::test]
async fn a_saved_widget_logs_how_it_was_saved_and_never_its_name_or_code(_app: Application) -> laravel::Result<()> {
    let _bun = bun_accepting_everything();
    let widget = WidgetDefinition::factory().create().await?;
    let logs = Logs::capture();

    let updated = definitions::update(&widget, &widget.manifest, &widget.source, WidgetOrigin::Mcp)
        .await?
        .expect("an update");
    definitions::revert(&updated, 1, WidgetOrigin::Web)
        .await?
        .expect("a revert");

    assert_eq!(
        logs.infos("User widget saved"),
        [
            json!({ "source": "mcp", "action": "updated", "revision": "2" }),
            json!({ "source": "web", "action": "reverted", "revision": "3" }),
        ]
    );

    Ok(())
}
