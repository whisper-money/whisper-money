//! `App\Http\Controllers\Api\FullImportController`: the wizard that imports everything from
//! another app. The browser reads the file, sends the plan (what to do with each account and
//! category), stages the rows in chunks and starts the import, which a job then writes.

mod chunks;
mod plan;

use laravel::db;
use laravel::prelude::*;
use serde_json::{Value, json};

use crate::config::accounts::Accounts;
use crate::enums::{ImportChunkKind, ImportStage, ImportStatus};
use crate::http::handlers::translate;
use crate::jobs::ProcessFullImportJob;
use crate::models::{Import, ImportPolicy, User};
use crate::rules::{RawInput, trimmed_input};
use crate::services::imports::{banks, presenter};

pub use chunks::store as store_chunk;

// @parity route:GET /api/full-imports/context
pub async fn context(Authenticated(mut user): Authenticated<User>) -> laravel::Result<Json<Value>> {
    forbid_unless_can_use(&user, None).await?;

    Ok(Json(presenter::context(&mut user).await?))
}

/// The bank behind each account name of the file, from the catalog or the user's own.
// @parity route:POST /api/full-imports/bank-matches
// @parity form-request:App\Http\Requests\Api\MatchFullImportBanksRequest
pub async fn bank_matches(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Json<Value>> {
    forbid_unless_can_use(&user, Some("This action is unauthorized.")).await?;
    let body = trimmed_input(request.parse()?);

    let mut input = RawInput::default();
    let names = input.required("names", body.get("names")).and_then(|names| {
        let Some(items) = names.as_array() else {
            input.reject("names", "The names field must be an array.");
            return None;
        };
        input.max_items("names", items.len(), 200);
        let mut texts = Vec::with_capacity(items.len());
        for (index, item) in items.iter().enumerate() {
            let field = format!("names.{index}");
            if let Some(item) = input.required(&field, Some(item))
                && let Some(text) = input.text(&field, item, 255)
            {
                texts.push(text.to_owned());
            }
        }
        Some(texts)
    });
    let names = input.validated(names)?;

    let matches: serde_json::Map<String, Value> = banks::matches(&user, &names)
        .await?
        .into_iter()
        .map(|(name, bank)| {
            let bank = bank.map(|bank| json!({ "id": bank.id, "name": bank.name, "logo": bank.logo }));
            (name, bank.unwrap_or(Value::Null))
        })
        .collect();

    Ok(Json(
        json!({ "matches": crate::models::array_json::as_decoded_array(&Value::Object(matches)) }),
    ))
}

/// Creates the draft the rows are staged on, replacing any draft an abandoned upload left.
// @parity route:POST /api/full-imports
pub async fn store(Authenticated(mut user): Authenticated<User>, request: Request) -> laravel::Result<Response> {
    forbid_unless_can_use(&user, Some("This action is unauthorized.")).await?;
    let body = trimmed_input(request.parse()?);
    let space_id = user.active_space().await?.id;
    let plan = plan::validate(&user, space_id, &body).await?;

    let user_id = user.id;
    let created = while_holding_user(user_id, async || {
        if let Some(refusal) = refusal_for(user_id).await? {
            return Ok(Err(refusal));
        }

        // An upload abandoned halfway left a draft behind with nothing written from it yet; its
        // staged rows go with it.
        let drafts = Import::query()
            .filter(Import::user_id.eq(user_id) & Import::status.eq(ImportStatus::Draft))
            .get()
            .await?;
        for draft in drafts {
            draft.delete().await?;
        }

        let import = Import::create()
            .user_id(user_id)
            .space_id(Some(space_id))
            .source(plan.source)
            .file_name(plan.file_name.clone())
            .mode(plan.mode)
            .status(ImportStatus::Draft)
            .plan(Some(json!({
                "accounts": plan.accounts,
                "categories": plan.categories,
                "expected": {
                    "transactions": plan.expected_transactions,
                    "balances": plan.expected_balances,
                },
            })))
            .options(Some(json!({ "profile": plan.profile })))
            .stats(Some(json!({ "stage": ImportStage::Upload })))
            .await?;

        Ok(Ok(import))
    })
    .await?;

    Ok(match created {
        Ok(import) => (StatusCode::CREATED, Json(presenter::status(&import))).into_response(),
        Err(refusal) => refusal,
    })
}

/// Queues the import once every row it expects is staged. Two starts sent at once (a double
/// click, a retried request, two tabs) must not both queue a job, or the new accounts would be
/// written twice: the draft is claimed with a conditional update, under the user's row lock.
// @parity route:POST /api/full-imports/{import}/start
pub async fn start(Authenticated(user): Authenticated<User>, mut import: Import) -> laravel::Result<Response> {
    authorize_draft(&user, &import).await?;

    for kind in ImportChunkKind::ALL {
        if import.staged_row_count(kind).await? != import.expected_rows(kind) {
            return Ok((
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(json!({ "message": translate("Some rows did not reach the server. Try the import again.") })),
            )
                .into_response());
        }
    }

    let claimed = while_holding_user(user.id, async || {
        if let Some(refusal) = refusal_for(user.id).await? {
            return Ok(Err(refusal));
        }
        let claimed = import
            .transition([ImportStatus::Draft], ImportStatus::Queued, |update| update)
            .await?;

        Ok(if claimed { Ok(()) } else { Err(already_running()) })
    })
    .await?;
    if let Err(refusal) = claimed {
        return Ok(refusal);
    }

    if let Err(error) = queue(&mut import).await {
        // Claimed but never queued, the import would block every later one: it goes back to a draft,
        // its staged rows kept, and the user can start it again.
        tracing::error!(import_id = %import.id, %error, "The full import could not be queued");
        if import
            .transition([ImportStatus::Queued], ImportStatus::Draft, |update| update)
            .await?
        {
            import.record_stage(ImportStage::Upload).await?;

            return Ok((
                StatusCode::SERVICE_UNAVAILABLE,
                Json(json!({ "message": translate("The import could not be sent. Try again.") })),
            )
                .into_response());
        }
        // The job got to it all the same: sending it again would import everything twice, so the
        // answer is where the import is.
    }
    let import = import.fresh().await?.unwrap_or(import);

    Ok(Json(presenter::status(&import)).into_response())
}

async fn queue(import: &mut Import) -> laravel::Result<()> {
    import.record_stage(ImportStage::Queued).await?;

    ProcessFullImportJob { import: import.clone() }.dispatch().await?;

    Ok(())
}

// @parity route:GET /api/full-imports/{import}
pub async fn show(Authenticated(user): Authenticated<User>, import: Import) -> laravel::Result<Json<Value>> {
    user.authorize(ImportPolicy::view, &import).await?;

    Ok(Json(presenter::status(&import)))
}

/// Only the owner adds to a draft, only while the full import is open to them, and only before
/// it starts.
async fn authorize_draft(user: &User, import: &Import) -> laravel::Result<()> {
    user.authorize(ImportPolicy::update, import).await?;
    forbid_unless_can_use(user, None).await?;
    if import.status != ImportStatus::Draft {
        return Err(laravel::abort_with(409, translate("This import has already started.")));
    }

    Ok(())
}

/// A 403 for a user the full import is closed to: a bare `abort_unless(…, 403)`, or a form
/// request's `authorize()` with its message.
async fn forbid_unless_can_use(user: &User, message: Option<&str>) -> laravel::Result<()> {
    if user.can_use_full_import(&Accounts::current().await?).await? {
        return Ok(());
    }

    Err(message.map_or_else(|| laravel::abort(403), |message| laravel::abort_with(403, message)))
}

/// Runs the callback in a transaction holding the user's row, so two requests of one user can't
/// both see no import running.
async fn while_holding_user<T>(
    user_id: laravel::str::Uuid,
    callback: impl AsyncFnOnce() -> laravel::Result<T>,
) -> laravel::Result<T> {
    db::transaction(async |_| {
        User::query()
            .filter(User::id.eq(user_id))
            .lock_for_update()
            .first()
            .await?;

        callback().await
    })
    .await
}

async fn refusal_for(user_id: laravel::str::Uuid) -> laravel::Result<Option<Response>> {
    let mine = || Import::query().filter(Import::user_id.eq(user_id));
    if mine().filter(Import::running()).exists().await? {
        return Ok(Some(already_running()));
    }
    if mine().filter(Import::status.eq(ImportStatus::Undoing)).exists().await? {
        return Ok(Some(conflict(
            "An earlier import is still being undone. Try again in a moment.",
        )));
    }

    Ok(None)
}

fn already_running() -> Response {
    conflict("An import is already running. Wait for it to finish first.")
}

fn conflict(message: &str) -> Response {
    (StatusCode::CONFLICT, Json(json!({ "message": translate(message) }))).into_response()
}
