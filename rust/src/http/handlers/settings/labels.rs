//! `App\Http\Controllers\Settings\LabelController`: the labels settings page, and the label
//! picker's "create" option, which posts here as JSON.

use laravel::inertia::{self, Page, props};
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::validation::{
    Field, Rule, RuleError, Rules, Sometimes, ValidRequest, ValidatesRequest, ValidationRule, invalid,
};
use serde_json::{Value, json};

use crate::enums::{LabelSource, PALETTE};
use crate::http::handlers::translate;
use crate::http::redirects::back;
use crate::models::concerns::{Archivable, SoftDeletes};
use crate::models::{Label, LabelPolicy, User};

/// The keys of a label PHP has just created, which holds only what it wrote.
const CREATED_LABEL_KEYS: [&str; 6] = ["name", "color", "user_id", "id", "updated_at", "created_at"];

/// `StoreLabelRequest`.
// @parity form-request:App\Http\Requests\Settings\StoreLabelRequest
#[laravel::input]
pub struct StoreLabel {
    #[validate(required, max_length(255))]
    name: String,
    #[validate(required)]
    color: String,
}

impl ValidatesRequest for StoreLabel {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        request.authenticated().await
    }

    async fn rules(&self, request: &Request, rules: Rules) -> laravel::Result<Rules> {
        let user: User = request.user().await?.or_abort(401)?;

        Ok(rules
            .field(
                "name",
                [Rule::custom(AvailableLabelName {
                    user_id: user.id,
                    ignore: None,
                })],
            )
            .field("color", [Rule::one_of(PALETTE)]))
    }
}

/// `UpdateLabelRequest`: either field may be left out.
// @parity form-request:App\Http\Requests\Settings\UpdateLabelRequest
#[laravel::input]
pub struct UpdateLabel {
    #[validate(required, max_length(255))]
    name: Sometimes<String>,
    #[validate(required)]
    color: Sometimes<String>,
}

impl ValidatesRequest for UpdateLabel {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        request.authenticated().await
    }

    async fn rules(&self, request: &Request, rules: Rules) -> laravel::Result<Rules> {
        let user: User = request.user().await?.or_abort(401)?;
        let label: Label = request.model("label").await?;

        Ok(rules
            .field(
                "name",
                [Rule::custom(AvailableLabelName {
                    user_id: user.id,
                    ignore: Some(label.id),
                })],
            )
            .field("color", [Rule::one_of(PALETTE)]))
    }
}

/// `ArchiveLabelRequest`: only the label's owner may archive it.
// @parity form-request:App\Http\Requests\Settings\ArchiveLabelRequest
#[laravel::input]
pub struct ArchiveLabel {
    #[validate(required)]
    archived: bool,
}

impl ValidatesRequest for ArchiveLabel {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        let Some(user) = request.user::<User>().await? else {
            return Ok(false);
        };
        let label: Label = request.model("label").await?;

        user.can(LabelPolicy::update, &label).await
    }
}

/// The labels the user manages here, archived ones last, each group by name. Savings goal
/// labels are managed through their goal.
// @parity route:GET /settings/labels
// @parity inertia:settings/labels
pub async fn index(Authenticated(user): Authenticated<User>) -> laravel::Result<Page> {
    let labels = Label::query()
        .filter(Label::user_id.eq(user.id) & Label::user_managed() & Label::not_deleted())
        .order_by(laravel::db::raw!("archived_at is not null"))
        .order_by(Label::name)
        .get()
        .await?;

    Ok(inertia::render("settings/labels", props! { "labels" => labels }))
}

// @parity route:POST /settings/labels
pub async fn store(
    Authenticated(user): Authenticated<User>,
    input: ValidRequest<StoreLabel>,
) -> laravel::Result<Response> {
    let (form, request) = input.into_parts();

    let label = create!(Label {
        name: form.name,
        color: form.color,
        user_id: user.id,
    })
    .await?;

    if request.wants_json() {
        return Ok((StatusCode::CREATED, Json(json!({ "data": created_label(&label)? }))).into_response());
    }

    Ok(to_index().into_response())
}

// @parity route:PATCH /settings/labels/{label}
pub async fn update(
    Authenticated(user): Authenticated<User>,
    mut label: Label,
    Valid(form): Valid<UpdateLabel>,
) -> laravel::Result<Redirect> {
    user.authorize(LabelPolicy::update, &label).await?;

    let mut changes = label.update();
    if let Sometimes::Present(name) = form.name {
        changes = changes.name(name);
    }
    if let Sometimes::Present(color) = form.color {
        changes = changes.color(color);
    }
    changes.await?;

    Ok(to_index())
}

/// Archives or unarchives the label (`SetLabelArchived`): an archived label stays on what
/// carries it but can't be assigned anew. Archiving it again keeps the first date. A savings
/// goal's label is archived with its goal.
// @parity route:PATCH /settings/labels/{label}/archived
pub async fn update_archived(mut label: Label, input: ValidRequest<ArchiveLabel>) -> laravel::Result<Redirect> {
    let (form, request) = input.into_parts();
    if label.source == LabelSource::SavingsGoal {
        invalid!(archived => "This label tracks a savings goal's contributions, so it cannot be archived on its own. Archive the goal instead.");
    }

    let archived_at = match form.archived {
        true => Some(label.archived_at.unwrap_or_else(|| laravel::now().timestamp())),
        false => None,
    };
    if archived_at != label.archived_at {
        update!(label {
            archived_at: archived_at
        })
        .await?;
    }

    Ok(back(&request))
}

// @parity route:DELETE /settings/labels/{label}
pub async fn destroy(Authenticated(user): Authenticated<User>, mut label: Label) -> laravel::Result<Redirect> {
    user.authorize(LabelPolicy::delete, &label).await?;

    update!(label {
        deleted_at: laravel::now().timestamp()
    })
    .await?;

    Ok(to_index())
}

fn to_index() -> Redirect {
    Redirect::to(laravel::url::to("/settings/labels"))
}

fn created_label(label: &Label) -> laravel::Result<Value> {
    let mut attributes = serde_json::to_value(label)?;
    if let Value::Object(map) = &mut attributes {
        map.retain(|key, _| CREATED_LABEL_KEYS.contains(&key.as_str()));
    }

    Ok(attributes)
}

/// `App\Rules\AvailableLabelName`: no other live label of the user has the name. A clash with
/// an archived label says so, since unarchiving it is most likely what the user wants.
struct AvailableLabelName {
    user_id: Uuid,
    ignore: Option<Uuid>,
}

impl ValidationRule for AvailableLabelName {
    async fn validate(&self, field: &Field<'_>) -> Result<(), RuleError> {
        let Some(name) = field.value.and_then(|value| value.as_str()) else {
            return Ok(());
        };

        let mut clash = Label::user_id.eq(self.user_id) & Label::name.eq(name) & Label::not_deleted();
        if let Some(ignore) = self.ignore {
            clash &= !Label::id.eq(ignore);
        }
        let Some(clash) = Label::first_where(clash).await? else {
            return Ok(());
        };

        if clash.is_archived() {
            return Err(RuleError::invalid(
                translate("There is an archived label called “:name”. Unarchive it instead of reusing its name.")
                    .replace(":name", &clash.name),
            ));
        }

        Err(field.reject("The :attribute has already been taken."))
    }
}
