//! `App\Actions\CreateDefaultCategories`: the category tree a new user starts with, in their
//! language.
//!
//! The trees are `default_categories.json`, generated from the PHP action
//! (`tests/Unit/Actions/DefaultCategoriesRustDataTest.php` regenerates it and fails while it
//! differs).

use std::collections::HashMap;
use std::sync::LazyLock;

use laravel::model::row;
use laravel::str::{self, Uuid};
use serde::Deserialize;

use crate::enums::{CategoryCashflowDirection, CategoryType};
use crate::models::concerns::SoftDeletes;
use crate::models::{Category, Space, User};

/// One default category. `parent` names the default category it nests under, in the same
/// language.
#[derive(Clone, Debug, Deserialize)]
pub struct DefaultCategory {
    pub name: String,
    pub parent: Option<String>,
    pub icon: String,
    pub color: String,
    pub r#type: CategoryType,
    #[serde(default)]
    pub cashflow_direction: CategoryCashflowDirection,
}

#[derive(Deserialize)]
struct DefaultCategories {
    en: Vec<DefaultCategory>,
    es: Vec<DefaultCategory>,
}

static DEFAULT_CATEGORIES: LazyLock<DefaultCategories> = LazyLock::new(|| {
    serde_json::from_str(include_str!("default_categories.json")).expect("default_categories.json is valid")
});

/// The default categories in `locale`: Spanish for `es`, English for anything else
/// (`getDefaultCategories`).
#[must_use]
pub fn default_categories(locale: &str) -> &'static [DefaultCategory] {
    if locale == "es" {
        &DEFAULT_CATEGORIES.es
    } else {
        &DEFAULT_CATEGORIES.en
    }
}

/// The name the default category called `name` in English is seeded under in `locale`:
/// `localizedCategoryName()`. Seeders name categories in English so one dataset works in both
/// languages; a name that isn't a default category's is kept.
#[must_use]
pub fn localized_category_name<'a>(name: &'a str, locale: &str) -> &'a str {
    if locale != "es" {
        return name;
    }
    DEFAULT_CATEGORIES
        .en
        .iter()
        .zip(&DEFAULT_CATEGORIES.es)
        .find(|(english, _)| english.name == name)
        .map_or(name, |(_, spanish)| spanish.name.as_str())
}

/// Seeds the user's active space with the default categories of their language (`language`
/// when they have none), skipping those the space already has by name. A child whose parent
/// the space already had nests under that one.
///
/// Like the PHP action it writes the rows in two inserts, roots then children, without model
/// hooks; new IDs are version 4 UUIDs, as `Str::uuid()` makes them.
pub async fn create_default_categories(user: &mut User, language: &str) -> laravel::Result<()> {
    let space = user.active_space().await?;
    let locale = user.locale.clone().unwrap_or_else(|| language.to_owned());
    let defaults = default_categories(&locale);

    let mut ids_by_name: HashMap<String, Uuid> = existing_categories(&space, defaults).await?;
    let pending: Vec<_> = defaults
        .iter()
        .filter(|category| !ids_by_name.contains_key(&category.name))
        .map(|category| (str::uuid(), category))
        .collect();
    if pending.is_empty() {
        return Ok(());
    }
    for (id, category) in &pending {
        ids_by_name.insert(category.name.clone(), *id);
    }

    let (children, roots): (Vec<_>, Vec<_>) = pending.into_iter().partition(|(_, category)| category.parent.is_some());
    let rows = |categories: Vec<(Uuid, &DefaultCategory)>| {
        categories
            .into_iter()
            .map(|(id, category)| {
                let parent_id = category
                    .parent
                    .as_ref()
                    .and_then(|parent| ids_by_name.get(parent).copied());

                row!(Category {
                    id: id,
                    name: &category.name,
                    icon: &category.icon,
                    color: &category.color,
                    r#type: category.r#type,
                    cashflow_direction: category.cashflow_direction,
                    user_id: user.id,
                    space_id: space.id,
                    parent_id: parent_id,
                })
            })
            .collect::<Vec<_>>()
    };

    let roots = rows(roots);
    if !roots.is_empty() {
        Category::insert(roots).await?;
    }
    let children = rows(children);
    if !children.is_empty() {
        Category::insert(children).await?;
    }

    Ok(())
}

/// The space's live categories named like a default one, in one query.
async fn existing_categories(space: &Space, defaults: &[DefaultCategory]) -> laravel::Result<HashMap<String, Uuid>> {
    let names: Vec<&str> = defaults.iter().map(|category| category.name.as_str()).collect();

    let existing = Category::query()
        .filter(Category::space_id.eq(space.id) & Category::name.is_in(names) & Category::not_deleted())
        .get()
        .await?;

    Ok(existing
        .into_iter()
        .map(|category| (category.name, category.id))
        .collect())
}
