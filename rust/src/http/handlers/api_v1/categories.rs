//! `Api\V1\CategoryController` with `CategoryResource`, its form requests and
//! `App\Services\Categories\CategoryWriter`: the caller's own categories in a space, a tree at
//! most [`Category::MAX_DEPTH`] levels deep whose children take their root's type and cashflow
//! direction.

use laravel::db;
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::validation::invalid;
use serde_json::{Value, json};

use super::cursor::{self, NEWEST_FIRST};
use super::input::{ApiInput, Rule, Validator};
use super::{enum_from, enum_value, owned, space_of};
use crate::enums::{CategoryCashflowDirection, CategoryDeletionStrategy, CategoryType, PALETTE};
use crate::models::concerns::SoftDeletes;
use crate::models::{Category, Misplacement, Space, User, model_date};
use crate::rules::laravel_uuid;
use crate::space_resolver::owned_in_space;

pub(crate) const TYPES: &[&str] = &["income", "expense", "transfer", "savings", "investment"];
pub(crate) const DIRECTIONS: &[&str] = &["hidden", "inflow", "outflow"];
pub(crate) const STRATEGIES: &[&str] = &["reparent", "promote", "cascade"];

const NAME_TAKEN: &str = "A category with that name already exists at this level.";

/// The caller's categories in the space, newest first.
// @parity route:GET /api/v1/categories
pub async fn index(Authenticated(mut user): Authenticated<User>, request: Request) -> laravel::Result<Json<Value>> {
    let space = space_of(&mut user, &ApiInput::query(&request)).await?;
    let query = Category::query().filter(owned_in_space::<Category>(&user, &space) & Category::not_deleted());

    cursor::paginate(&request, "categories", query, NEWEST_FIRST, resource).await
}

// @parity route:GET /api/v1/categories/{category}
pub async fn show(
    Authenticated(mut user): Authenticated<User>,
    Params(id): Params<String>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let space = space_of(&mut user, &ApiInput::query(&request)).await?;

    Ok(Json(
        json!({ "data": resource(&owned(Category::query(), &user, &space, &id).await?) }),
    ))
}

/// Creates a category: a root of the given type, or a child that takes its parent's type and
/// cashflow direction whatever the request says.
// @parity route:POST /api/v1/categories
// @parity form-request:App\Http\Requests\Api\V1\StoreCategoryRequest
pub async fn store(Authenticated(mut user): Authenticated<User>, mut request: Request) -> laravel::Result<Response> {
    let input = ApiInput::read(&mut request).await?;
    let parent_in_space = ParentInSpace::look_up(&mut user, &input).await?;
    let in_space = |value: &Value| parent_in_space.check(value);
    let mut validator = Validator::new(&input);
    field_rules(&mut validator, true);
    validator
        .field(
            "parent_id",
            &[
                Rule::Bail,
                Rule::Sometimes,
                Rule::Nullable,
                Rule::String,
                Rule::Check(&in_space),
            ],
        )
        .refuse_unknown_fields()
        .finish()?;

    let space = space_of(&mut user, &input).await?;
    let parent = parent_of(&user, &space, &input).await?;
    let category = create(&user, &space, &input, parent.as_ref()).await?;

    Ok((StatusCode::CREATED, Json(json!({ "data": resource(&category) }))).into_response())
}

/// Changes the fields sent. A `parent_id` moves the category (`null` to the root level); a child
/// keeps its parent's type and direction, and the subtree follows the category's type.
// @parity route:PATCH /api/v1/categories/{category}
// @parity form-request:App\Http\Requests\Api\V1\UpdateCategoryRequest
pub async fn update(
    Authenticated(mut user): Authenticated<User>,
    Params(id): Params<String>,
    mut request: Request,
) -> laravel::Result<Json<Value>> {
    let input = ApiInput::read(&mut request).await?;
    let space = space_of(&mut user, &input).await?;
    let category = owned(Category::query(), &user, &space, &id).await?;
    let parent_in_space = ParentInSpace::look_up(&mut user, &input).await?;
    let in_space = |value: &Value| parent_in_space.check(value);
    let mut validator = Validator::new(&input);
    field_rules(&mut validator, false);
    validator
        .field(
            "parent_id",
            &[
                Rule::Bail,
                Rule::Sometimes,
                Rule::Nullable,
                Rule::String,
                Rule::Check(&in_space),
            ],
        )
        .refuse_unknown_fields()
        .finish()?;

    let parent = parent_of(&user, &space, &input).await?;
    let category = change(category, &space, &input, parent).await?;

    Ok(Json(json!({ "data": resource(&category) })))
}

/// Deletes the category, uncategorizing its transactions. Its children are moved up to its own
/// parent (`reparent`, the default), to the root level (`promote`), or deleted with it
/// (`cascade`).
// @parity route:DELETE /api/v1/categories/{category}
// @parity form-request:App\Http\Requests\Api\V1\DeleteCategoryRequest
pub async fn destroy(
    Authenticated(mut user): Authenticated<User>,
    Params(id): Params<String>,
    mut request: Request,
) -> laravel::Result<Json<Value>> {
    let input = ApiInput::read(&mut request).await?;
    let space = space_of(&mut user, &input).await?;
    let category = owned(Category::query(), &user, &space, &id).await?;
    let mut validator = Validator::new(&input);
    strategy_rule(&mut validator);
    validator.refuse_unknown_fields().finish()?;

    let strategy = delete(&category, &input).await?;

    Ok(Json(json!({
        "id": category.id,
        "deleted": true,
        "strategy": enum_value(strategy),
    })))
}

/// `CategoryWriter::createRules` and `updateRules`.
pub(crate) fn field_rules(validator: &mut Validator<'_>, creating: bool) {
    let presence = || if creating { Rule::Required } else { Rule::Sometimes };
    validator
        .field("name", &[presence(), Rule::String, Rule::Max(255)])
        .field("icon", &[presence(), Rule::String, Rule::Max(255)])
        .field("color", &[presence(), Rule::OneOf(&PALETTE)])
        .field("type", &[presence(), Rule::OneOf(TYPES)])
        .field("cashflow_direction", &[Rule::Sometimes, Rule::OneOf(DIRECTIONS)]);
}

/// Creates the validated category under `parent`, or as a root: `CategoryWriter::create`.
///
/// # Errors
///
/// Fails when the parent is too deep or the name is taken, or when the row can't be written.
pub(crate) async fn create(
    user: &User,
    space: &Space,
    input: &ApiInput,
    parent: Option<&Category>,
) -> laravel::Result<Category> {
    if let Some(parent) = parent {
        assert_placement(parent, None).await?;
    }
    let kind = match parent {
        Some(parent) => parent.r#type,
        None => input.text("type").and_then(enum_from).or_abort(422)?,
    };
    let name = input.text("name").unwrap_or_default();
    assert_name_free(user.id, space, name, parent.map(|parent| parent.id), None).await?;

    let created = create!(Category {
        user_id: user.id,
        space_id: Some(space.id),
        name: name,
        icon: input.text("icon"),
        color: input.text("color"),
        r#type: kind,
        cashflow_direction: cashflow_direction_for(kind, parent, input.text("cashflow_direction")),
        parent_id: parent.map(|parent| parent.id),
    })
    .await;

    Category::find_or_fail(refuse_name_taken_elsewhere(created)?.id).await
}

/// Writes the validated edit. `parent` is where a `parent_id` sent moves the category, `None` for
/// the root level: `CategoryWriter::update`.
///
/// # Errors
///
/// Fails when it can't go under the parent or the name is taken there, or when a row can't be
/// written.
pub(crate) async fn change(
    mut category: Category,
    space: &Space,
    input: &ApiInput,
    parent: Option<Category>,
) -> laravel::Result<Category> {
    let parent = if input.has("parent_id") {
        if let Some(parent) = &parent {
            assert_placement(parent, Some(&category)).await?;
        }
        parent
    } else {
        current_parent(&category, space).await?
    };
    let kind = match &parent {
        Some(parent) => parent.r#type,
        None => input.text("type").and_then(enum_from).unwrap_or(category.r#type),
    };
    let requested_direction = match input.text("cashflow_direction").filter(|sent| !sent.trim().is_empty()) {
        Some(direction) => direction.to_owned(),
        None => enum_value(category.cashflow_direction),
    };
    let name = input.text("name").unwrap_or(&category.name).to_owned();
    assert_name_free(
        category.user_id,
        space,
        &name,
        parent.as_ref().map(|parent| parent.id),
        Some(category.id),
    )
    .await?;

    db::transaction(async |_| {
        let changed = update!(category {
            name: &name,
            icon: input.text("icon").map(str::to_owned).or(category.icon.clone()),
            color: input.text("color").map(str::to_owned).or(category.color.clone()),
            r#type: kind,
            cashflow_direction: cashflow_direction_for(kind, parent.as_ref(), Some(&requested_direction)),
            parent_id: parent.as_ref().map(|parent| parent.id),
        })
        .await;
        refuse_name_taken_elsewhere(changed)?;
        category.sync_descendant_types().await
    })
    .await?;

    Category::find_or_fail(category.id).await
}

/// The rule of what happens to a deleted category's children.
pub(crate) fn strategy_rule(validator: &mut Validator<'_>) {
    validator.field("strategy", &[Rule::Sometimes, Rule::OneOf(STRATEGIES)]);
}

/// Deletes the category with the strategy sent (`reparent` when none is), which it gives back.
///
/// # Errors
///
/// Fails when a child's name is taken where it goes, or when the rows can't be written.
pub(crate) async fn delete(category: &Category, input: &ApiInput) -> laravel::Result<CategoryDeletionStrategy> {
    let strategy = input.text("strategy").and_then(enum_from).unwrap_or_default();
    let deleted = db::transaction(async |_| match strategy {
        CategoryDeletionStrategy::Cascade => category.delete_subtree().await,
        CategoryDeletionStrategy::Promote => category.detach_children_and_delete(None).await,
        CategoryDeletionStrategy::Reparent => category.detach_children_and_delete(category.parent_id).await,
    })
    .await;
    match deleted {
        Err(error) if db::is_unique_violation(&error) => invalid!(
            strategy => "A category with the same name already exists at the destination level. Rename it first."
        ),
        result => result?,
    }

    Ok(strategy)
}

/// `CategoryResource`.
// @parity api-resource:App\Http\Resources\V1\CategoryResource
fn resource(category: &Category) -> Value {
    json!({
        "id": category.id,
        "space_id": category.space_id,
        "name": category.name,
        "icon": category.icon,
        "color": category.color,
        "type": enum_value(category.r#type),
        "cashflow_direction": enum_value(category.cashflow_direction),
        "parent_id": category.parent_id,
        "created_at": category.created_at.map(model_date::iso8601),
    })
}

/// The `parent_id` rule (`ChecksIdsInSpace::inSpace`): one of the caller's categories in the
/// request's space. Looking it up resolves the space, so an inaccessible `space` fails the whole
/// request with its own error, as PHP's rule throws it mid-validation.
struct ParentInSpace {
    found: Vec<String>,
}

impl ParentInSpace {
    async fn look_up(user: &mut User, input: &ApiInput) -> laravel::Result<Self> {
        let Some(id) = input.text("parent_id").and_then(laravel_uuid) else {
            return Ok(Self { found: Vec::new() });
        };
        let space = space_of(user, input).await?;
        let found = Category::query()
            .filter(owned_in_space::<Category>(user, &space) & Category::not_deleted() & Category::id.eq(id))
            .pluck(Category::id)
            .await?;

        Ok(Self {
            found: found.iter().map(Uuid::to_string).collect(),
        })
    }

    /// The rule's message for a value that isn't one of them.
    fn check(&self, value: &Value) -> Option<String> {
        let found = value.as_str().is_some_and(|id| self.found.contains(&id.to_lowercase()));

        (!found).then(|| "The :attribute is not a category of yours in this space.".to_owned())
    }
}

/// The parent the request names, `None` for the root level.
async fn parent_of(user: &User, space: &Space, input: &ApiInput) -> laravel::Result<Option<Category>> {
    match input.text("parent_id") {
        Some(id) => Ok(Some(owned(Category::query(), user, space, id).await?)),
        None => Ok(None),
    }
}

/// The category's parent, when it is still in the space (`CategoryWriter::currentParent`).
async fn current_parent(category: &Category, space: &Space) -> laravel::Result<Option<Category>> {
    let Some(parent_id) = category.parent_id else {
        return Ok(None);
    };

    Category::first_where(Category::space_id.eq(space.id) & Category::id.eq(parent_id) & Category::not_deleted()).await
}

/// `CategoryWriter::assertPlacement`: no cycle, and the moved subtree within the depth limit.
async fn assert_placement(parent: &Category, moving: Option<&Category>) -> laravel::Result<()> {
    match parent.misplacement(moving).await? {
        Some(Misplacement::Cycle) => {
            invalid!(parent_id => "A category cannot be nested under itself or one of its children.")
        }
        Some(Misplacement::TooDeep) => {
            invalid!(parent_id => format!("Categories can only be nested up to {} levels deep.", Category::MAX_DEPTH))
        }
        None => Ok(()),
    }
}

/// `CategoryWriter::assertNameFree`: no other live category of the user at the same level of the
/// space has the name.
async fn assert_name_free(
    user_id: Uuid,
    space: &Space,
    name: &str,
    parent_id: Option<Uuid>,
    ignore: Option<Uuid>,
) -> laravel::Result<()> {
    let mut clash = Category::space_id.eq(space.id)
        & Category::user_id.eq(user_id)
        & Category::name.eq(name)
        & Category::parent_id.eq(parent_id)
        & Category::not_deleted();
    if let Some(ignore) = ignore {
        clash &= Category::id.ne(ignore);
    }
    if Category::query().filter(clash).exists().await? {
        invalid!(name => NAME_TAKEN);
    }

    Ok(())
}

/// The unique index spans the user's spaces: a name taken at the same level of another space.
fn refuse_name_taken_elsewhere<T>(result: laravel::Result<T>) -> laravel::Result<T> {
    match result {
        Err(error) if db::is_unique_violation(&error) => {
            invalid!(name => "You already have a category with that name at this level in another space.")
        }
        result => result,
    }
}

/// `CategoryWriter::cashflowDirectionFor`: a child's is its parent's, a set-aside root's is an
/// outflow, a transfer root's is the requested one, anything else is hidden.
fn cashflow_direction_for(
    kind: CategoryType,
    parent: Option<&Category>,
    requested: Option<&str>,
) -> CategoryCashflowDirection {
    if let Some(parent) = parent {
        return parent.cashflow_direction;
    }

    match kind {
        CategoryType::Transfer => requested
            .and_then(enum_from)
            .unwrap_or_else(|| kind.default_cashflow_direction()),
        _ => kind.default_cashflow_direction(),
    }
}
