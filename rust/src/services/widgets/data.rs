//! Reading the data user widgets declare (`WidgetDefinitionService::data()` and `loadLazy()`): the
//! calls of their manifests, answered by the gateway as the user, with a line for the feature's
//! metrics.

use laravel::validation::InvalidInput;
use serde_json::{Map, Value};

use super::gateway::{self, Answer};
use super::manifest;
use super::variables::DashboardVariables;
use crate::enums::WidgetOrigin;
use crate::models::{User, WidgetDefinition};

/// What each widget's calls answer, in the order of `widgets`, by key: every call but the lazy
/// ones, which the widget loads on its own.
///
/// # Errors
///
/// Fails when the gateway's limiter can't be read.
pub async fn data(
    user: &User,
    widgets: &[WidgetDefinition],
    variables: &DashboardVariables,
    origin: WidgetOrigin,
) -> laravel::Result<Vec<Vec<(String, Answer)>>> {
    resolve_calls(user, widgets, variables, origin, false).await
}

/// What every lazy call of `widget` answers with its manifest's own params, as the agent's preview
/// hands them to `useLazyWidgetData()` (`lazyData()`).
///
/// # Errors
///
/// Fails when the gateway's limiter can't be read.
pub async fn lazy_data(
    user: &User,
    widget: &WidgetDefinition,
    variables: &DashboardVariables,
    origin: WidgetOrigin,
) -> laravel::Result<Vec<(String, Answer)>> {
    let answers = resolve_calls(user, std::slice::from_ref(widget), variables, origin, true).await?;

    Ok(answers.into_iter().flatten().collect())
}

async fn resolve_calls(
    user: &User,
    widgets: &[WidgetDefinition],
    variables: &DashboardVariables,
    origin: WidgetOrigin,
    lazy: bool,
) -> laravel::Result<Vec<Vec<(String, Answer)>>> {
    // Keyed `{position}.{key}`, as PHP keys them `{id}.{key}`, so the gateway dedupes across widgets.
    let mut calls = Vec::new();
    for (position, widget) in widgets.iter().enumerate() {
        for (key, call) in widget.manifest["data"].as_object().into_iter().flatten() {
            if is_lazy(call) == lazy {
                calls.push((format!("{position}.{key}"), call.clone()));
            }
        }
    }
    let mut result: Vec<Vec<(String, Answer)>> = widgets.iter().map(|_| Vec::new()).collect();
    if calls.is_empty() {
        return Ok(result);
    }

    let answers = gateway::resolve(user, &calls, variables).await?;
    log_usage(origin, widgets.len(), &answers);
    for (qualified, answer) in answers {
        let (position, key) = qualified.split_once('.').expect("a qualified key");
        let position: usize = position.parse().expect("a widget's position");
        result[position].push((key.to_owned(), answer));
    }

    Ok(result)
}

/// One lazy call of `widget`, loaded by the widget with `params` merged over the manifest's own.
/// The endpoint stays the manifest's, and the merged params go through the checks a saved
/// manifest goes through, then the endpoint's own rules.
///
/// # Errors
///
/// Fails with a validation error when `key` names no lazy call or the params don't fit its
/// endpoint, or when the gateway's limiter can't be read.
pub async fn load_lazy(
    user: &User,
    widget: &WidgetDefinition,
    key: &str,
    params: &Map<String, Value>,
    variables: &DashboardVariables,
) -> laravel::Result<Answer> {
    let Some(mut call) = widget.manifest["data"]
        .get(key)
        .filter(|call| call.is_object() && is_lazy(call))
        .cloned()
    else {
        return Err(InvalidInput::new()
            .with(
                "key",
                format!("The widget's manifest declares no lazy data call named \"{key}\"."),
            )
            .into());
    };

    call["params"] = Value::Object(merged(call.get("params"), params));
    if let Err(fields) = manifest::validate_call(key, &call) {
        let mut invalid = InvalidInput::new();
        for (field, messages) in fields {
            for message in messages {
                invalid.add(field.clone(), message);
            }
        }

        return Err(invalid.into());
    }

    let mut answers = gateway::resolve(user, &[(key.to_owned(), call)], variables).await?;
    log_usage(WidgetOrigin::Web, 1, &answers);

    Ok(answers.remove(0).1)
}

/// `[...$manifest, ...$overrides]`: a string key of the overrides replaces the manifest's, and an
/// integer one is appended, numbered after the others.
fn merged(manifest: Option<&Value>, overrides: &Map<String, Value>) -> Map<String, Value> {
    let mut merged = Map::new();
    let mut next = 0_u64;
    let manifest = manifest.and_then(Value::as_object).into_iter().flatten();
    for (key, value) in manifest.chain(overrides) {
        if php_integer_key(key) {
            merged.insert(next.to_string(), value.clone());
            next += 1;
        } else {
            merged.insert(key.clone(), value.clone());
        }
    }

    merged
}

/// Whether PHP reads an array key as an integer: `5` and `-5`, not `05` or `5.0`.
fn php_integer_key(key: &str) -> bool {
    let digits = key.strip_prefix('-').unwrap_or(key);
    !digits.is_empty()
        && digits.bytes().all(|byte| byte.is_ascii_digit())
        && (digits == "0" || !digits.starts_with('0'))
        && key != "-0"
        && key.parse::<i64>().is_ok()
}

fn is_lazy(call: &Value) -> bool {
    call.get("lazy") == Some(&Value::Bool(true))
}

/// A count for the feature's metrics: how many calls a read made and how many the API refused,
/// the row cap cut short, or the gateway's limiter turned away. Never what they asked or answered.
fn log_usage(origin: WidgetOrigin, widgets: usize, answers: &[(String, Answer)]) {
    let failed = answers.iter().filter(|(_, answer)| answer.status >= 400).count();
    let truncated = answers
        .iter()
        .filter(|(_, answer)| answer.status < 400 && answer.body["truncated"] == Value::Bool(true))
        .count();
    let rate_limited = answers.iter().filter(|(_, answer)| answer.status == 429).count();

    tracing::info!(
        source = origin.as_str(),
        widgets,
        calls = answers.len(),
        failed_calls = failed,
        truncated_calls = truncated,
        rate_limited_calls = rate_limited,
        "User widget data read"
    );
}
