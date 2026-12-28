//! `Api\V1\LabelController` with `LabelResource`, its form requests and
//! `App\Services\Labels\LabelWriter`: the caller's own labels in a space. A savings goal's label
//! is renamed, archived and deleted with its goal, never on its own.

use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::validation::invalid;
use serde_json::{Value, json};

use super::cursor::{self, NEWEST_FIRST};
use super::input::{ApiInput, Rule, Validator};
use super::{enum_value, owned, space_of};
use crate::enums::{LabelSource, PALETTE};
use crate::http::handlers::is_empty_value;
use crate::models::concerns::{Archivable, SoftDeletes};
use crate::models::{Label, Space, User, model_date};
use crate::space_resolver::owned_in_space;

const NAME_TAKEN: &str = "A label with that name already exists.";

/// The caller's labels in the space, newest first, archived ones included.
// @parity route:GET /api/v1/labels
pub async fn index(Authenticated(mut user): Authenticated<User>, request: Request) -> laravel::Result<Json<Value>> {
    let space = space_of(&mut user, &ApiInput::query(&request)).await?;
    let query = Label::query().filter(owned_in_space::<Label>(&user, &space) & Label::not_deleted());

    cursor::paginate(&request, "labels", query, NEWEST_FIRST, resource).await
}

// @parity route:GET /api/v1/labels/{label}
pub async fn show(
    Authenticated(mut user): Authenticated<User>,
    Params(id): Params<String>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let space = space_of(&mut user, &ApiInput::query(&request)).await?;

    Ok(Json(
        json!({ "data": resource(&owned(Label::query(), &user, &space, &id).await?) }),
    ))
}

// @parity route:POST /api/v1/labels
// @parity form-request:App\Http\Requests\Api\V1\StoreLabelRequest
pub async fn store(Authenticated(mut user): Authenticated<User>, mut request: Request) -> laravel::Result<Response> {
    let input = ApiInput::read(&mut request).await?;
    let mut validator = Validator::new(&input);
    create_rules(&mut validator);
    validator.refuse_unknown_fields().finish()?;

    let space = space_of(&mut user, &input).await?;
    let label = create(&user, &space, &input).await?;

    Ok((StatusCode::CREATED, Json(json!({ "data": resource(&label) }))).into_response())
}

/// Changes the fields sent: the name, the color, or whether the label is archived (an archived
/// label stays on what carries it but can't be assigned anew).
// @parity route:PATCH /api/v1/labels/{label}
// @parity form-request:App\Http\Requests\Api\V1\UpdateLabelRequest
pub async fn update(
    Authenticated(mut user): Authenticated<User>,
    Params(id): Params<String>,
    mut request: Request,
) -> laravel::Result<Json<Value>> {
    let input = ApiInput::read(&mut request).await?;
    let space = space_of(&mut user, &input).await?;
    let mut label = owned(Label::query(), &user, &space, &id).await?;
    let mut validator = Validator::new(&input);
    update_rules(&mut validator);
    validator.refuse_unknown_fields();
    refuse_goal_label_edit(&mut validator, &label, &input);
    validator.finish()?;

    change(&mut label, &space, &input).await?;

    Ok(Json(json!({ "data": resource(&label) })))
}

/// Deletes (soft-deletes) the label.
// @parity route:DELETE /api/v1/labels/{label}
// @parity form-request:App\Http\Requests\Api\V1\DeleteLabelRequest
pub async fn destroy(
    Authenticated(mut user): Authenticated<User>,
    Params(id): Params<String>,
    mut request: Request,
) -> laravel::Result<Json<Value>> {
    let input = ApiInput::read(&mut request).await?;
    let space = space_of(&mut user, &input).await?;
    let mut label = owned(Label::query(), &user, &space, &id).await?;
    let mut validator = Validator::new(&input);
    validator.refuse_unknown_fields();
    refuse_goal_label_deletion(&mut validator, &label);
    validator.finish()?;

    delete(&mut label).await?;

    Ok(Json(json!({ "id": label.id, "deleted": true })))
}

/// `LabelWriter::createRules`.
pub(crate) fn create_rules(validator: &mut Validator<'_>) {
    validator
        .field("name", &[Rule::Required, Rule::String, Rule::Max(255)])
        .field("color", &[Rule::Required, Rule::OneOf(&PALETTE)]);
}

/// `LabelWriter::updateRules`.
pub(crate) fn update_rules(validator: &mut Validator<'_>) {
    validator
        .field("name", &[Rule::Sometimes, Rule::String, Rule::Max(255)])
        .field("color", &[Rule::Sometimes, Rule::OneOf(&PALETTE)])
        .field("archived", &[Rule::Sometimes, Rule::Boolean]);
}

/// `LabelWriter::savingsGoalLabelErrors` of an edit: a goal's label is renamed and archived with it.
pub(crate) fn refuse_goal_label_edit(validator: &mut Validator<'_>, label: &Label, input: &ApiInput) {
    if label.source != LabelSource::SavingsGoal {
        return;
    }
    if input.has("name") {
        validator.add(
            "name",
            "This label carries the name of the savings goal it tracks, so it is renamed with the goal. Its color can still be changed.",
        );
    }
    if input.has("archived") {
        validator.add(
            "archived",
            "This label tracks a savings goal's contributions, so it cannot be archived on its own. Archive the goal instead.",
        );
    }
}

/// `LabelWriter::savingsGoalLabelErrors` of a deletion.
pub(crate) fn refuse_goal_label_deletion(validator: &mut Validator<'_>, label: &Label) {
    if label.source == LabelSource::SavingsGoal {
        validator.add(
            "label",
            "This label tracks a savings goal's contributions, so it can only go away with the goal.",
        );
    }
}

/// Creates the validated label.
///
/// # Errors
///
/// Fails when the name is taken, or when the row can't be written.
pub(crate) async fn create(user: &User, space: &Space, input: &ApiInput) -> laravel::Result<Label> {
    let name = input.text("name").unwrap_or_default();
    assert_name_free(user.id, space, name, None).await?;
    let label = create!(Label {
        user_id: user.id,
        space_id: Some(space.id),
        name: name,
        color: input.text("color").unwrap_or_default(),
    })
    .await?;

    Label::find_or_fail(label.id).await
}

/// Writes the validated edit of the label.
///
/// # Errors
///
/// Fails when the name is taken, or when the row can't be written.
pub(crate) async fn change(label: &mut Label, space: &Space, input: &ApiInput) -> laravel::Result<()> {
    let name = match input.text("name") {
        Some(name) => {
            assert_name_free(label.user_id, space, name, Some(label.id)).await?;
            name.to_owned()
        }
        None => label.name.clone(),
    };
    let archived_at = match input.get("archived") {
        Some(archived) if !is_empty_value(archived) => {
            Some(label.archived_at.unwrap_or_else(|| laravel::now().timestamp()))
        }
        Some(_) => None,
        None => label.archived_at,
    };
    update!(label {
        name: name,
        color: input.text("color").map_or_else(|| label.color.clone(), str::to_owned),
        archived_at: archived_at,
    })
    .await
}

/// Soft-deletes the label.
///
/// # Errors
///
/// Fails when the row can't be written.
pub(crate) async fn delete(label: &mut Label) -> laravel::Result<()> {
    update!(label {
        deleted_at: laravel::now().timestamp()
    })
    .await
}

/// `LabelResource`.
// @parity api-resource:App\Http\Resources\V1\LabelResource
fn resource(label: &Label) -> Value {
    json!({
        "id": label.id,
        "space_id": label.space_id,
        "name": label.name,
        "color": label.color,
        "source": enum_value(label.source),
        "archived": label.is_archived(),
        "archived_at": label.archived_at.map(model_date::iso8601),
        "created_at": label.created_at.map(model_date::iso8601),
    })
}

/// `LabelWriter::assertNameFree`: no other live label of the user in the space has the name. A
/// clash with an archived one says so, since unarchiving it is most likely what the user wants.
async fn assert_name_free(user_id: Uuid, space: &Space, name: &str, ignore: Option<Uuid>) -> laravel::Result<()> {
    let mut clash =
        Label::space_id.eq(space.id) & Label::user_id.eq(user_id) & Label::name.eq(name) & Label::not_deleted();
    if let Some(ignore) = ignore {
        clash &= Label::id.ne(ignore);
    }
    let Some(clash) = Label::first_where(clash).await? else {
        return Ok(());
    };

    if clash.is_archived() {
        invalid!(name => format!(
            "There is an archived label called “{}”. Unarchive it instead of reusing its name.",
            clash.name
        ));
    }

    invalid!(name => NAME_TAKEN)
}
