//! `App\Services\Widgets\WidgetSdkReference`: everything an agent needs to write a widget that
//! passes on the first try, read from the same sources the save checks against. The prose is
//! `resources/mcp/widget-sdk.json`, a copy of PHP's: change both until the cutover.

use indexmap::IndexMap;
use serde_json::{Map, Value, json};

use super::endpoints::{ENDPOINTS, ParameterKind};
use super::{manifest, state};
use crate::config::widgets::Widgets;
use crate::models::{Dashboard, WidgetDefinition, WidgetRevision};

const PROSE: &str = include_str!("../../../resources/mcp/widget-sdk.json");
/// The validator's closed lists, as `scripts/widgets/generate-sdk-reference.ts` wrote them.
const LISTS: &str = include_str!("../../../../resources/js/widgets/widget-sdk-reference.json");
/// The precompiled classes a widget may use.
const CLASSES: &str = include_str!("../../../../resources/js/widgets/widget-classes.json");

/// The container variants an agent is told of, narrowest first.
const CONTAINER_VARIANTS: [&str; 5] = ["@sm:", "@md:", "@lg:", "@xl:", "@3xl:"];

/// The whole reference (`toArray()`).
///
/// # Errors
///
/// Fails when one of the files isn't JSON.
pub fn reference() -> laravel::Result<Value> {
    let prose: Value = serde_json::from_str(PROSE)?;
    let lists: Map<String, Value> = serde_json::from_str(LISTS)?;
    let max_rows = laravel::config().section::<Widgets>().gateway_max_rows;

    let mut reference = Map::new();
    for key in ["rules", "manifest", "source"] {
        reference.insert(key.to_owned(), prose[key].clone());
    }
    reference.extend(lists);
    for key in ["component_docs", "responsive_example"] {
        reference.insert(key.to_owned(), prose[key].clone());
    }
    reference.insert("classes".to_owned(), classes(&prose["classes"])?);
    reference.insert("endpoints".to_owned(), endpoints());
    reference.insert(
        "limits".to_owned(),
        json!({
            "widgets_per_user": WidgetDefinition::MAX_PER_USER,
            "revisions_kept": WidgetRevision::MAX_KEPT,
            "dashboards_per_user": Dashboard::MAX_PER_USER,
            "widgets_per_dashboard": Dashboard::MAX_WIDGETS,
            "rows_per_paginated_call": max_rows,
            "state_keys_per_widget": manifest::MAX_STATE_KEYS,
            "state_bytes_per_widget": state::MAX_BYTES,
        }),
    );

    Ok(Value::Object(reference))
}

/// The precompiled classes, folded by utility so the list stays readable: `text-{xs,sm,base}`.
/// Container variants share one list.
fn classes(prose: &Value) -> laravel::Result<Value> {
    let file: Value = serde_json::from_str(CLASSES)?;
    let mut by_variant: IndexMap<&str, Vec<&str>> = IndexMap::new();
    for class in file["classes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        let (variant, utility) = class.split_at(class.rfind(':').map_or(0, |separator| separator + 1));
        by_variant.entry(variant).or_default().push(utility);
    }
    let of = |variant: &str| fold(by_variant.get(variant).map_or(&[], Vec::as_slice));
    let variants: Vec<&str> = CONTAINER_VARIANTS
        .into_iter()
        .filter(|variant| by_variant.contains_key(variant))
        .collect();

    Ok(json!({
        "note": prose["note"],
        "base": of(""),
        "dark:": of("dark:"),
        "hover:": of("hover:"),
        "container_variants": {
            "variants": variants,
            "classes": of(variants.first().copied().unwrap_or_default()),
            "note": prose["container_note"],
        },
    }))
}

fn fold(classes: &[&str]) -> Vec<String> {
    let mut groups: IndexMap<String, Vec<Option<&str>>> = IndexMap::new();
    for class in classes {
        let sign = if class.starts_with('-') { "-" } else { "" };
        let bare = class.trim_start_matches('-');
        let (utility, suffix) = match bare.split_once('-') {
            Some((utility, suffix)) => (utility, Some(suffix)),
            None => (bare, None),
        };
        groups.entry(format!("{sign}{utility}")).or_default().push(suffix);
    }

    let mut folded = Vec::new();
    for (utility, suffixes) in groups {
        if suffixes.contains(&None) {
            folded.push(utility.clone());
        }
        let suffixes: Vec<&str> = suffixes.into_iter().flatten().collect();
        match suffixes.as_slice() {
            [] => {}
            [suffix] => folded.push(format!("{utility}-{suffix}")),
            _ => folded.push(format!("{utility}-{{{}}}", suffixes.join(","))),
        }
    }

    folded
}

fn endpoints() -> Value {
    ENDPOINTS
        .iter()
        .map(|endpoint| {
            let params: Map<String, Value> = endpoint
                .parameters
                .iter()
                .map(|(name, kind)| {
                    let kind = match kind {
                        ParameterKind::Value => "value",
                        ParameterKind::List => "list",
                    };

                    ((*name).to_owned(), json!(kind))
                })
                .collect();
            // PHP writes an empty array, which has no keys, as a list.
            let params = if params.is_empty() {
                json!([])
            } else {
                Value::Object(params)
            };

            json!({ "endpoint": endpoint.name, "params": params, "listable": endpoint.listable })
        })
        .collect()
}
