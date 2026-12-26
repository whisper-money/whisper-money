//! `App\Services\Ai\CategoryCatalog`: the closed, indexed list of a user's leaf categories the
//! categorization models choose from. A category is named by its position, never its id, so a
//! model can't make an id up; the catalog maps the position back.

use std::collections::{HashMap, HashSet};

use laravel::str::Uuid;
use serde::Serialize;

use crate::enums::{CategoryCashflowDirection, CategoryType};
use crate::models::Category;
use crate::models::concerns::SoftDeletes;

/// How many ancestors a path climbs at most: `Category::MAX_DEPTH`.
const MAX_DEPTH: usize = 3;

/// One choice, as the models read it.
#[derive(Clone, Debug, Serialize)]
pub struct CatalogOption {
    pub index: usize,
    /// "parent > child".
    pub path: String,
    pub r#type: CategoryType,
    pub direction: CategoryCashflowDirection,
}

#[derive(Clone, Debug, Default)]
pub struct CategoryCatalog {
    ids: Vec<Uuid>,
    options: Vec<CatalogOption>,
}

impl CategoryCatalog {
    /// The user's categories no other category nests under, along the user's unique name index:
    /// the indexes the model answers with are positions in this list. PHP leaves the query
    /// unordered and MySQL usually reads it along that index, but may scan the table instead
    /// (in primary-key order) when its statistics say the user holds most of it; the order is
    /// spelled out here so the list, and the requests built from it, never depend on the plan.
    ///
    /// # Errors
    ///
    /// Fails when the categories can't be read.
    pub async fn for_user(user_id: Uuid) -> laravel::Result<Self> {
        let categories = Category::query()
            .filter(Category::user_id.eq(user_id) & Category::not_deleted())
            .order_by(laravel::db::col("parent_unique_marker"))
            .order_by(laravel::db::col("name"))
            .get()
            .await?;
        let by_id: HashMap<Uuid, &Category> = categories.iter().map(|category| (category.id, category)).collect();
        let parent_ids: HashSet<Uuid> = categories.iter().filter_map(|category| category.parent_id).collect();

        let mut catalog = Self::default();
        for category in categories.iter().filter(|category| !parent_ids.contains(&category.id)) {
            catalog.options.push(CatalogOption {
                index: catalog.ids.len(),
                path: path(category, &by_id),
                r#type: category.r#type,
                direction: category.cashflow_direction,
            });
            catalog.ids.push(category.id);
        }

        Ok(catalog)
    }

    #[must_use]
    pub fn options(&self) -> &[CatalogOption] {
        &self.options
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.options.is_empty()
    }

    /// The category at `index`, `None` when there is none.
    #[must_use]
    pub fn category_id_for_index(&self, index: Option<i64>) -> Option<Uuid> {
        self.ids.get(usize::try_from(index?).ok()?).copied()
    }

    /// The path of a leaf category, `None` when it isn't one.
    #[must_use]
    pub fn path_for_category_id(&self, category_id: Uuid) -> Option<&str> {
        let index = self.ids.iter().position(|id| *id == category_id)?;

        Some(&self.options[index].path)
    }
}

/// A category's path from its top ancestor, `Parent > Child`, climbing at most `MAX_DEPTH` levels.
pub(crate) fn path(category: &Category, by_id: &HashMap<Uuid, &Category>) -> String {
    let mut parts = vec![category.name.as_str()];
    let mut current = category;
    for _ in 0..MAX_DEPTH {
        let Some(parent) = current.parent_id.and_then(|id| by_id.get(&id)) else {
            break;
        };
        current = parent;
        parts.insert(0, &current.name);
    }

    parts.join(" > ")
}
