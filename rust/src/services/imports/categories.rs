//! `ImportCategoryWriter`: the categories plan of a full import turned into category ids, reusing
//! the ones matched to the user's own and creating the rest, parents before their children.

use std::collections::HashMap;

use laravel::str::Uuid;
use serde_json::{Value, json};

use crate::enums::CategoryType;
use crate::models::concerns::{BelongsToSpace, SoftDeletes};
use crate::models::{Category, Import};

/// Plan key => category id.
pub type CategoryIds = HashMap<String, Uuid>;

pub async fn write(import: &mut Import, plan: &[Value]) -> laravel::Result<CategoryIds> {
    let by_key: HashMap<&str, &Value> = plan
        .iter()
        .filter_map(|entry| Some((entry["key"].as_str()?, entry)))
        .collect();
    let mut ids = CategoryIds::new();

    for (key, entry) in unique_in_order(plan) {
        if entry["action"] == "match"
            && let Some(id) = entry["category_id"].as_str().and_then(|id| id.parse().ok())
        {
            ids.insert(key.to_owned(), id);
        }
    }

    let mut creates: Vec<(&str, &Value)> = unique_in_order(plan)
        .into_iter()
        .filter(|(_, entry)| entry["action"] == "create")
        .collect();
    creates.sort_by_key(|(_, entry)| depth_in_plan(entry, &by_key));

    let mut created = 0;
    for (key, entry) in creates {
        let parent_id = entry["parent_key"].as_str().and_then(|parent| ids.get(parent).copied());
        let (category, was_created) = find_or_create(import, entry, parent_id).await?;
        ids.insert(key.to_owned(), category.id);
        created += usize::from(was_created);
    }

    import
        .record_stats(json!({ "categories": { "created": created, "matched": ids.len() - created } }))
        .await?;

    Ok(ids)
}

/// The plan keyed by `key` as `keyBy` keeps it: each key at its first position, with its last
/// entry.
fn unique_in_order(plan: &[Value]) -> Vec<(&str, &Value)> {
    let mut entries: Vec<(&str, &Value)> = Vec::new();
    let mut positions: HashMap<&str, usize> = HashMap::new();
    for entry in plan {
        let Some(key) = entry["key"].as_str() else {
            continue;
        };
        match positions.get(key) {
            Some(&position) => entries[position].1 = entry,
            None => {
                positions.insert(key, entries.len());
                entries.push((key, entry));
            }
        }
    }

    entries
}

/// How far down the plan's own tree an entry sits, which orders each after its parent.
fn depth_in_plan(entry: &Value, by_key: &HashMap<&str, &Value>) -> usize {
    let mut depth = 0;
    let mut parent_key = entry["parent_key"].as_str();
    while let Some(key) = parent_key
        && depth <= Category::MAX_DEPTH
    {
        depth += 1;
        parent_key = by_key.get(key).and_then(|parent| parent["parent_key"].as_str());
    }

    depth
}

/// A category of that name may already sit under the same parent in the import's space: it is
/// reused. A child takes its parent's type and cashflow direction.
async fn find_or_create(import: &Import, entry: &Value, parent_id: Option<Uuid>) -> laravel::Result<(Category, bool)> {
    let name = entry["name"].as_str().unwrap_or_default();
    let existing = in_space(import)
        .filter(parent_is(parent_id) & Category::name.eq(name))
        .first()
        .await?;
    if let Some(existing) = existing {
        return Ok((existing, false));
    }

    let parent = match parent_id {
        Some(parent_id) => in_space(import).filter(Category::id.eq(parent_id)).first().await?,
        None => None,
    };
    let (r#type, direction) = match &parent {
        Some(parent) => (parent.r#type, parent.cashflow_direction),
        None => {
            let r#type: CategoryType = serde_json::from_value(entry["type"].clone())?;
            (r#type, r#type.default_cashflow_direction())
        }
    };
    let parent_id = parent.map(|parent| parent.id);

    let category = Category::create()
        .user_id(import.user_id)
        .space_id(import.space_id)
        .parent_id(parent_id)
        .name(available_name(import, name, parent_id).await?)
        .icon(entry["icon"].as_str().map(str::to_owned))
        .color(entry["color"].as_str().map(str::to_owned))
        .r#type(r#type)
        .cashflow_direction(direction)
        .import_id(Some(import.id))
        .await?;

    Ok((category, true))
}

/// Category names are unique per user and parent across all of the user's spaces, so a name
/// another space already uses gets the source in brackets.
async fn available_name(import: &Import, name: &str, parent_id: Option<Uuid>) -> laravel::Result<String> {
    let taken = async |candidate: &str| {
        Category::query()
            .filter(
                Category::user_id.eq(import.user_id)
                    & parent_is(parent_id)
                    & Category::name.eq(candidate)
                    & Category::not_deleted(),
            )
            .exists()
            .await
    };
    if !taken(name).await? {
        return Ok(name.to_owned());
    }

    let suffixed = format!("{name} ({})", import.source.name_suffix());
    let mut candidate = suffixed.clone();
    let mut attempt = 2;
    while taken(&candidate).await? {
        candidate = format!("{suffixed} {attempt}");
        attempt += 1;
    }

    Ok(candidate)
}

fn in_space(import: &Import) -> laravel::db::Builder<Category> {
    let space = import
        .space_id
        .map_or_else(|| Category::space_id.is_null(), Category::for_space);

    Category::query().filter(Category::user_id.eq(import.user_id) & space & Category::not_deleted())
}

fn parent_is(parent_id: Option<Uuid>) -> laravel::db::Condition {
    match parent_id {
        Some(parent_id) => Category::parent_id.eq(parent_id),
        None => Category::parent_id.is_null(),
    }
}
