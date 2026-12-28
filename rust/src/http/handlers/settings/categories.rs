//! `App\Http\Controllers\Settings\CategoryController`: the category tree on the categories
//! settings page.

use laravel::db;
use laravel::inertia::{self, Page, props};
use laravel::model::create;
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::validation::{
    DatabaseRules, Field, Rule, RuleError, Rules, Sometimes, ValidatesRequest, ValidationRule, invalid,
};

use crate::enums::{CategoryCashflowDirection, CategoryDeletionStrategy, CategoryType, PALETTE};
use crate::http::handlers::translate;
use crate::http::middleware::current_language;
use crate::locale::language_line;
use crate::models::concerns::SoftDeletes;
use crate::models::{Category, CategoryPolicy, Misplacement, User};

/// The unique index a duplicate name hits when two requests race past the `unique` rule.
const UNIQUE_NAME_INDEX: &str = "categories_user_id_parent_name_active_unique";

/// `StoreCategoryRequest` and `UpdateCategoryRequest`, which differ only in the category the
/// name and the parent are checked against.
///
/// A child takes its parent's type and cashflow direction whatever the form says
/// (`PreparesCategoryAttributes`); a root's direction follows its type, except a transfer's,
/// which the form picks (`ResolvesCategoryCashflowDirection`).
// @parity form-request:App\Http\Requests\Settings\StoreCategoryRequest
// @parity form-request:App\Http\Requests\Settings\UpdateCategoryRequest
#[laravel::input]
pub struct CategoryForm {
    #[validate(required, max_length(255))]
    name: String,
    parent_id: Sometimes<Option<Uuid>>,
    #[validate(required)]
    icon: String,
    #[validate(required)]
    color: String,
    r#type: Option<String>,
    cashflow_direction: Sometimes<Option<String>>,
}

impl ValidatesRequest for CategoryForm {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        request.authenticated().await
    }

    async fn rules(&self, request: &Request, rules: Rules) -> laravel::Result<Rules> {
        let user: User = request.user().await?.or_abort(401)?;
        let category = match request.route("category") {
            Some(_) => Some(request.model::<Category>("category").await?),
            None => None,
        };
        let parent_id = self.parent_id();

        let mut unique_name = Rule::unique(Category::name).filter(
            Category::user_id.eq(user.id)
                & Category::not_deleted()
                & parent_id.map_or_else(|| Category::parent_id.is_null(), |id| Category::parent_id.eq(id)),
        );
        if let Some(category) = &category {
            unique_name = unique_name.ignore(category.id);
        }

        let has_parent = self.parent(&user).await?.is_some();
        let rules = rules
            .field("name", [unique_name])
            .field("color", [Rule::one_of(PALETTE)])
            .field("parent_id", [Rule::custom(ValidCategoryParent { user, category })]);
        if has_parent {
            return Ok(rules);
        }

        let rules = rules.field(
            "type",
            [Rule::required(), Rule::one_of(CategoryType::ALL.map(type_name))],
        );
        if self.root_type() != Some(CategoryType::Transfer) {
            return Ok(rules);
        }

        Ok(rules.field(
            "cashflow_direction",
            [Rule::required(), Rule::one_of(["hidden", "inflow", "outflow"])],
        ))
    }
}

impl CategoryForm {
    fn parent_id(&self) -> Option<Uuid> {
        self.parent_id.present().copied().flatten()
    }

    /// The parent the form names, if it is one of the user's live categories.
    async fn parent(&self, user: &User) -> laravel::Result<Option<Category>> {
        let Some(parent_id) = self.parent_id() else {
            return Ok(None);
        };

        Category::first_where(Category::id.eq(parent_id) & Category::user_id.eq(user.id) & Category::not_deleted())
            .await
    }

    fn root_type(&self) -> Option<CategoryType> {
        self.r#type
            .as_deref()
            .and_then(|name| CategoryType::ALL.into_iter().find(|kind| type_name(*kind) == name))
    }

    /// The type and cashflow direction the category gets, once the form is valid.
    async fn classification(&self, user: &User) -> laravel::Result<(CategoryType, CategoryCashflowDirection)> {
        if let Some(parent) = self.parent(user).await? {
            return Ok((parent.r#type, parent.cashflow_direction));
        }

        let kind = self.root_type().or_abort(422)?;
        if kind != CategoryType::Transfer {
            return Ok((kind, kind.default_cashflow_direction()));
        }

        let direction = match self.cashflow_direction.present().cloned().flatten().as_deref() {
            Some("inflow") => CategoryCashflowDirection::Inflow,
            Some("outflow") => CategoryCashflowDirection::Outflow,
            _ => CategoryCashflowDirection::Hidden,
        };

        Ok((kind, direction))
    }
}

/// `DeleteCategoryRequest`: what happens to the category's children, lifting them to its own
/// parent unless the request says otherwise.
// @parity form-request:App\Http\Requests\Settings\DeleteCategoryRequest
#[laravel::input]
#[validate(authenticated)]
pub struct DeleteCategory {
    strategy: Option<CategoryDeletionStrategy>,
}

// @parity route:GET /settings/categories
// @parity inertia:settings/categories
pub async fn index(Authenticated(user): Authenticated<User>) -> laravel::Result<Page> {
    let categories = Category::query()
        .filter(Category::user_id.eq(user.id) & Category::not_deleted())
        .order_by(Category::name)
        .get()
        .await?;

    Ok(inertia::render(
        "settings/categories",
        props! { "categories" => categories },
    ))
}

// @parity route:POST /settings/categories
pub async fn store(
    Authenticated(user): Authenticated<User>,
    Valid(form): Valid<CategoryForm>,
) -> laravel::Result<Redirect> {
    let (kind, direction) = form.classification(&user).await?;

    let created = create!(Category {
        name: &form.name,
        icon: &form.icon,
        color: &form.color,
        r#type: kind,
        cashflow_direction: direction,
        parent_id: form.parent_id(),
        user_id: user.id,
    })
    .await;
    reject_duplicate_name(created)?;

    Ok(to_index())
}

/// Saves the category, then gives its subtree its type. A form without `parent_id` leaves the
/// category where it is.
// @parity route:PATCH /settings/categories/{category}
pub async fn update(
    Authenticated(user): Authenticated<User>,
    mut category: Category,
    Valid(form): Valid<CategoryForm>,
) -> laravel::Result<Redirect> {
    user.authorize(CategoryPolicy::update, &category).await?;
    let (kind, direction) = form.classification(&user).await?;

    let mut changes = category
        .update()
        .name(&form.name)
        .icon(&form.icon)
        .color(&form.color)
        .r#type(kind)
        .cashflow_direction(direction);
    if let Sometimes::Present(parent_id) = form.parent_id {
        changes = changes.parent_id(parent_id);
    }
    reject_duplicate_name(changes.await)?;
    category.sync_descendant_types().await?;

    Ok(to_index())
}

/// Soft-deletes the category and uncategorizes its transactions; its children follow the
/// request's strategy.
// @parity route:DELETE /settings/categories/{category}
pub async fn destroy(
    Authenticated(user): Authenticated<User>,
    category: Category,
    Valid(form): Valid<DeleteCategory>,
) -> laravel::Result<Redirect> {
    user.authorize(CategoryPolicy::delete, &category).await?;

    let new_parent = match form.strategy.unwrap_or_default() {
        CategoryDeletionStrategy::Cascade => {
            category.delete_subtree().await?;
            return Ok(to_index());
        }
        CategoryDeletionStrategy::Promote => None,
        CategoryDeletionStrategy::Reparent => category.parent_id,
    };

    match category.detach_children_and_delete(new_parent).await {
        Err(error) if db::is_unique_violation(&error) => invalid!(
            strategy => translate("A category with the same name already exists at the destination level. Rename it first.")
        ),
        result => result?,
    }

    Ok(to_index())
}

fn to_index() -> Redirect {
    Redirect::to(laravel::url::to("/settings/categories"))
}

/// A name the `unique` rule let through but the index refused (a race) is still a validation
/// error on `name`.
fn reject_duplicate_name<T>(result: laravel::Result<T>) -> laravel::Result<T> {
    match result {
        Err(error) if db::is_unique_violation(&error) && error.to_string().contains(UNIQUE_NAME_INDEX) => {
            // PHP names the field itself here, so it stays `name` in every language.
            invalid!(name => language_line(&current_language(), "validation.unique").replace(":attribute", "name"))
        }
        result => result,
    }
}

fn type_name(kind: CategoryType) -> &'static str {
    match kind {
        CategoryType::Income => "income",
        CategoryType::Expense => "expense",
        CategoryType::Transfer => "transfer",
        CategoryType::Savings => "savings",
        CategoryType::Investment => "investment",
    }
}

/// `App\Rules\ValidCategoryParent`: the parent is one of the user's live categories, isn't the
/// category itself or one of its descendants, and leaves the moved subtree within
/// [`Category::MAX_DEPTH`] levels.
struct ValidCategoryParent {
    user: User,
    category: Option<Category>,
}

impl ValidationRule for ValidCategoryParent {
    async fn validate(&self, field: &Field<'_>) -> Result<(), RuleError> {
        let Some(parent_id) = field
            .value
            .and_then(|value| value.as_str())
            .and_then(|id| id.parse::<Uuid>().ok())
        else {
            return Ok(());
        };
        let parent = Category::first_where(
            Category::user_id.eq(self.user.id) & Category::id.eq(parent_id) & Category::not_deleted(),
        )
        .await?;
        let Some(parent) = parent else {
            return Err(RuleError::invalid(translate(
                "The selected parent category is invalid.",
            )));
        };

        match parent.misplacement(self.category.as_ref()).await? {
            Some(Misplacement::Cycle) => Err(RuleError::invalid(translate(
                "A category cannot be nested under itself or one of its children.",
            ))),
            Some(Misplacement::TooDeep) => Err(RuleError::invalid(
                translate("Categories can only be nested up to :max levels deep.")
                    .replace(":max", &Category::MAX_DEPTH.to_string()),
            )),
            None => Ok(()),
        }
    }
}
