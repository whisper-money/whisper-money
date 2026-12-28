//! `App\Services\Widgets\WidgetDefinitionService`: the user widgets an agent writes, and where
//! they are placed. Who may do what is the callers' job (`WidgetDefinitionPolicy`).

use laravel::db;
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::str::Uuid;
use serde_json::{Map, Value};

use super::state::WidgetStateSchema;
use super::{InvalidWidget, WidgetProblem, compiler, manifest};
use crate::enums::{SystemWidget, WidgetHeight, WidgetOrigin, WidgetWidth};
use crate::models::{Dashboard, DashboardWidget, User, WidgetDefinition, WidgetRevision};
use crate::support::money::number_format;
use crate::support::json_encoding;

/// The largest TSX a widget may have, in bytes. The compiler refuses anything over 60,000
/// characters too; this stops it before Bun starts.
pub const MAX_SOURCE_BYTES: usize = 60_000;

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

/// A manifest once valid with its source and the module it compiles to (`WidgetContent`).
struct WidgetContent {
    manifest: Value,
    source: String,
    js: String,
}

impl WidgetContent {
    fn name(&self) -> String {
        self.manifest["name"].as_str().unwrap_or_default().to_owned()
    }
}

/// Goes back to revision `number` by saving its content as a new revision (`revert()`). It is
/// validated and compiled again: a rule added since it was saved applies to it too.
///
/// # Errors
///
/// Fails when the database can't be read or written; answers [`InvalidWidget`] when the widget has
/// no such revision or its content no longer passes.
pub async fn revert(
    widget: &WidgetDefinition,
    number: i64,
    origin: WidgetOrigin,
) -> laravel::Result<Result<WidgetDefinition, InvalidWidget>> {
    let revision = match u32::try_from(number) {
        Ok(number) => {
            WidgetRevision::query()
                .filter(WidgetRevision::widget_definition_id.eq(widget.id) & WidgetRevision::number.eq(number))
                .first()
                .await?
        }
        Err(_) => None,
    };
    let Some(revision) = revision else {
        let kept = WidgetRevision::query()
            .filter(WidgetRevision::widget_definition_id.eq(widget.id))
            .order_by(WidgetRevision::number)
            .pluck(WidgetRevision::number)
            .await?;
        let kept: Vec<String> = kept.iter().map(ToString::to_string).collect();
        return Ok(Err(InvalidWidget::at(
            "revision",
            format!(
                "The widget has no revision {number}. Its revisions kept are: {}.",
                kept.join(", ")
            ),
            None,
        )));
    };

    let content = match check(&revision.manifest, &revision.source).await {
        Ok(content) => content,
        Err(invalid) => return Ok(Err(invalid)),
    };
    save(widget.id, &content, origin, Some(revision.number)).await.map(Ok)
}

/// A new widget of the user's, at its first revision (`create()`).
///
/// # Errors
///
/// Fails when the database can't be read or written; answers [`InvalidWidget`] when the user keeps
/// too many widgets or the content doesn't pass.
pub async fn create(
    user: &User,
    manifest: &Value,
    source: &str,
    origin: WidgetOrigin,
) -> laravel::Result<Result<WidgetDefinition, InvalidWidget>> {
    let owned = WidgetDefinition::query()
        .filter(WidgetDefinition::user_id.eq(user.id))
        .count()
        .await?;
    if usize::try_from(owned)? >= WidgetDefinition::MAX_PER_USER {
        return Ok(Err(InvalidWidget::at(
            "widget",
            format!(
                "You already have {} widgets, the most you can keep.",
                WidgetDefinition::MAX_PER_USER
            ),
            Some("Update one of them instead of creating another."),
        )));
    }
    let content = match check(manifest, source).await {
        Ok(content) => content,
        Err(invalid) => return Ok(Err(invalid)),
    };

    let id = db::transaction(async |_| {
        let widget = create!(WidgetDefinition {
            user_id: user.id,
            name: content.name(),
            manifest: content.manifest.clone(),
            source: content.source.clone(),
            compiled_js: content.js.clone(),
            created_via: origin,
            revision: 0,
        })
        .await?;
        save_revision(widget.id, &content, origin, None).await?;

        laravel::Result::Ok(widget.id)
    })
    .await?;
    log_saved(origin, None, 1);

    Ok(Ok(WidgetDefinition::find(id).await?.or_abort(404)?))
}

/// Saves a new revision of `widget` (`update()`).
///
/// # Errors
///
/// Fails when the database can't be read or written; answers [`InvalidWidget`] when the content
/// doesn't pass.
pub async fn update(
    widget: &WidgetDefinition,
    manifest: &Value,
    source: &str,
    origin: WidgetOrigin,
) -> laravel::Result<Result<WidgetDefinition, InvalidWidget>> {
    match check(manifest, source).await {
        Ok(content) => save(widget.id, &content, origin, None).await.map(Ok),
        Err(invalid) => Ok(Err(invalid)),
    }
}

/// The widget once `content` is its next revision.
async fn save(
    widget_id: Uuid,
    content: &WidgetContent,
    origin: WidgetOrigin,
    restored_from: Option<u32>,
) -> laravel::Result<WidgetDefinition> {
    let saved = db::transaction(async |_| save_revision(widget_id, content, origin, restored_from).await).await?;
    log_saved(origin, restored_from, saved);

    WidgetDefinition::find(widget_id).await?.or_abort(404)
}

/// The manifest once valid and the compiled module, or every reason why not (`check()`).
async fn check(manifest: &Value, source: &str) -> Result<WidgetContent, InvalidWidget> {
    if source.len() > MAX_SOURCE_BYTES {
        return Err(InvalidWidget::at(
            "source",
            format!(
                "The widget source is {} bytes; the most a widget may have is {}.",
                bytes(source.len()),
                bytes(MAX_SOURCE_BYTES)
            ),
            Some("Leave out what the widget does not draw, or split it into two widgets."),
        ));
    }

    let mut errors = Vec::new();
    let validated = match manifest::validate(manifest) {
        Ok(validated) => Some(validated),
        Err(fields) => {
            for (field, messages) in fields {
                for message in messages {
                    errors.push(WidgetProblem {
                        path: format!("manifest.{field}"),
                        message,
                        hint: None,
                    });
                }
            }
            None
        }
    };

    let compilation = compiler::compile(source).await;
    for error in compilation.errors {
        errors.push(WidgetProblem {
            path: format!("source:{}:{}", error.line, error.column),
            message: error.message,
            hint: None,
        });
    }

    match (validated, compilation.js) {
        (Some(manifest), Some(js)) if errors.is_empty() => Ok(WidgetContent {
            manifest: json_encoding::stored(&manifest),
            source: source.to_owned(),
            js,
        }),
        _ if errors.is_empty() => Err(InvalidWidget::at("source", "The widget could not be compiled.", None)),
        _ => Err(InvalidWidget { errors }),
    }
}

/// Makes `content` the widget's next revision, the widget locked so two saves can't take the same
/// number (`saveRevision()`), and gives back that number. Runs inside a transaction.
async fn save_revision(
    widget_id: Uuid,
    content: &WidgetContent,
    origin: WidgetOrigin,
    restored_from: Option<u32>,
) -> laravel::Result<u32> {
    let mut widget = WidgetDefinition::query()
        .filter(WidgetDefinition::id.eq(widget_id))
        .lock_for_update()
        .first()
        .await?
        .or_abort(404)?;
    let number = widget.revision + 1;
    // What the user wrote survives a new manifest where it still fits.
    let kept = WidgetStateSchema::of(&content.manifest).keep(widget.state.as_ref());
    let state = (!kept.is_empty()).then_some(Value::Object(kept));

    update!(widget {
        name: content.name(),
        manifest: content.manifest.clone(),
        source: content.source.clone(),
        compiled_js: content.js.clone(),
        state: state,
        revision: number,
        last_error: None,
        last_error_at: None,
    })
    .await?;

    create!(WidgetRevision {
        widget_definition_id: widget.id,
        number: number,
        manifest: content.manifest.clone(),
        source: content.source.clone(),
        compiled_js: content.js.clone(),
        created_via: origin,
        restored_from: restored_from,
    })
    .await?;

    // Keep the newest revisions: an agent fixing a widget in a loop saves one per try.
    if let Some(oldest_kept) = number.checked_sub(u32::try_from(WidgetRevision::MAX_KEPT)?) {
        WidgetRevision::query()
            .filter(WidgetRevision::widget_definition_id.eq(widget.id) & WidgetRevision::number.le(oldest_kept))
            .delete()
            .await?;
    }

    // Every placement whose size the new manifest no longer admits goes back to its default size.
    let placements = DashboardWidget::query()
        .filter(DashboardWidget::widget_definition_id.eq(widget.id))
        .get()
        .await?;
    let (width, height) = widget.default_size();
    for mut placement in placements {
        if !widget.allows_size(placement.width, placement.height) {
            update!(placement {
                width: width,
                height: height
            })
            .await?;
        }
    }

    Ok(number)
}

/// The save, once committed (`logSaved()`, which PHP defers with `DB::afterCommit`).
fn log_saved(origin: WidgetOrigin, restored_from: Option<u32>, revision: u32) {
    let action = match (restored_from, revision) {
        (Some(_), _) => "reverted",
        (None, 1) => "created",
        (None, _) => "updated",
    };
    tracing::info!(source = origin.as_str(), action, revision, "User widget saved");
}

/// PHP's `number_format()` of a byte count.
fn bytes(count: usize) -> String {
    number_format(f64::from(u32::try_from(count).unwrap_or(u32::MAX)), 0)
}
