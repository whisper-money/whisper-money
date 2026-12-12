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
use crate::models::concerns::{Archivable, SoftDeletes};
use crate::models::{Label, Space, User, php_date};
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
    Validator::new(&input)
        .field("name", &[Rule::Required, Rule::String, Rule::Max(255)])
        .field("color", &[Rule::Required, Rule::OneOf(&PALETTE)])
        .refuse_unknown_fields()
        .finish()?;

    let space = space_of(&mut user, &input).await?;
    let name = input.text("name").unwrap_or_default();
    assert_name_free(user.id, &space, name, None).await?;
    let label = create!(Label {
        user_id: user.id,
        space_id: Some(space.id),
        name: name,
        color: input.text("color").unwrap_or_default(),
    })
    .await?;

    Ok((
        StatusCode::CREATED,
        Json(json!({ "data": resource(&Label::find_or_fail(label.id).await?) })),
    )
        .into_response())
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
    validator
        .field("name", &[Rule::Sometimes, Rule::String, Rule::Max(255)])
        .field("color", &[Rule::Sometimes, Rule::OneOf(&PALETTE)])
        .field("archived", &[Rule::Sometimes, Rule::Boolean])
        .refuse_unknown_fields();
    if label.source == LabelSource::SavingsGoal {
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
    validator.finish()?;

    let name = match input.text("name") {
        Some(name) => {
            assert_name_free(label.user_id, &space, name, Some(label.id)).await?;
            name.to_owned()
        }
        None => label.name.clone(),
    };
    let archived_at = match input.get("archived") {
        Some(archived) if php_bool(archived) => Some(label.archived_at.unwrap_or_else(|| laravel::now().timestamp())),
        Some(_) => None,
        None => label.archived_at,
    };
    update!(label {
        name: name,
        color: input.text("color").map_or_else(|| label.color.clone(), str::to_owned),
        archived_at: archived_at,
    })
    .await?;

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
    if label.source == LabelSource::SavingsGoal {
        validator.add(
            "label",
            "This label tracks a savings goal's contributions, so it can only go away with the goal.",
        );
    }
    validator.finish()?;

    update!(label {
        deleted_at: laravel::now().timestamp()
    })
    .await?;

    Ok(Json(json!({ "id": label.id, "deleted": true })))
}

/// `LabelResource`.
fn resource(label: &Label) -> Value {
    json!({
        "id": label.id,
        "space_id": label.space_id,
        "name": label.name,
        "color": label.color,
        "source": enum_value(label.source),
        "archived": label.is_archived(),
        "archived_at": label.archived_at.map(php_date::iso8601),
        "created_at": label.created_at.map(php_date::iso8601),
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

/// PHP's `(bool)` of a value the `boolean` rule let through.
fn php_bool(value: &Value) -> bool {
    match value {
        Value::Bool(flag) => *flag,
        Value::Number(number) => number.as_i64() != Some(0),
        Value::String(text) => !(text.is_empty() || text == "0"),
        Value::Null => false,
        Value::Array(items) => !items.is_empty(),
        Value::Object(_) => true,
    }
}
