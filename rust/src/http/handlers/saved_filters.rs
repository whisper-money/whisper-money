//! `App\Http\Controllers\Api\SavedFilterController`: the transactions page's saved views, each a
//! named set of its filters with the analysis it opens with. Only their owner reads or changes
//! them, whatever space they were saved in.

use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::validation::InvalidInput;
use serde_json::{Map, Value, json};

use crate::enums::AnalysisMode;
use crate::models::{SavedFilter, User};
use crate::rules::php_int;
use crate::services::transaction_filters;

/// The keys of a saved filter PHP has just created, which holds only what it wrote and its id.
const CREATED_KEYS: [&str; 3] = ["name", "filters", "id"];

/// The user's saved filters, by name.
// @parity route:GET /api/saved-filters
pub async fn index(Authenticated(user): Authenticated<User>) -> laravel::Result<Json<Value>> {
    let saved_filters = SavedFilter::query()
        .filter(SavedFilter::user_id.eq(user.id))
        .order_by(SavedFilter::name)
        .get()
        .await?;

    Ok(Json(json!({ "data": saved_filters })))
}

// @parity route:POST /api/saved-filters
pub async fn store(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Response> {
    let body: Value = request.parse()?;
    let mut errors = InvalidInput::new();
    let name = name(&user, body.get("name"), &mut errors).await?;
    let filters = filters(body.get("filters"), &mut errors);
    if !errors.is_empty() {
        return Err(errors.into());
    }

    let saved_filter = create!(SavedFilter {
        user_id: user.id,
        name: name.unwrap_or_default(),
        filters: stored(filters)?,
    })
    .await?;

    let mut attributes = serde_json::to_value(&saved_filter)?;
    if let Value::Object(map) = &mut attributes {
        map.retain(|key, _| CREATED_KEYS.contains(&key.as_str()));
    }

    Ok((StatusCode::CREATED, Json(json!({ "data": attributes }))).into_response())
}

/// Replaces the saved filter's filters; its name stays.
// @parity route:PATCH /api/saved-filters/{savedFilter}
pub async fn update(
    Authenticated(user): Authenticated<User>,
    mut saved_filter: SavedFilter,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let body: Value = request.parse()?;
    let mut errors = InvalidInput::new();
    let filters = filters(body.get("filters"), &mut errors);
    if !errors.is_empty() {
        return Err(errors.into());
    }
    owned_by(&saved_filter, &user)?;

    update!(saved_filter {
        filters: stored(filters)?
    })
    .await?;

    data(&saved_filter)
}

/// How many days the saved filter's analysis covers, `null` for the page's default.
// @parity route:PATCH /api/saved-filters/{savedFilter}/analysis-days
pub async fn update_analysis_days(
    Authenticated(user): Authenticated<User>,
    mut saved_filter: SavedFilter,
    request: Request,
) -> laravel::Result<Json<Value>> {
    owned_by(&saved_filter, &user)?;
    let body: Value = request.parse()?;
    let analysis_days = analysis_days(body.get("analysis_days"))?;

    update!(saved_filter {
        analysis_days: analysis_days
    })
    .await?;

    data(&saved_filter)
}

/// Which view the saved filter's analysis opens on, `null` for the page's default.
// @parity route:PATCH /api/saved-filters/{savedFilter}/analysis-mode
pub async fn update_analysis_mode(
    Authenticated(user): Authenticated<User>,
    mut saved_filter: SavedFilter,
    request: Request,
) -> laravel::Result<Json<Value>> {
    owned_by(&saved_filter, &user)?;
    let body: Value = request.parse()?;
    let analysis_mode = match body.get("analysis_mode").filter(|value| !value.is_null()) {
        None => None,
        Some(value) => Some(serde_json::from_value::<AnalysisMode>(value.clone()).map_err(|_| {
            let mut errors = InvalidInput::new();
            errors.add("analysis_mode", "The selected analysis mode is invalid.");
            errors
        })?),
    };

    update!(saved_filter {
        analysis_mode: analysis_mode
    })
    .await?;

    data(&saved_filter)
}

// @parity route:DELETE /api/saved-filters/{savedFilter}
pub async fn destroy(
    Authenticated(user): Authenticated<User>,
    saved_filter: SavedFilter,
) -> laravel::Result<Json<Value>> {
    owned_by(&saved_filter, &user)?;

    saved_filter.delete().await?;

    Ok(Json(json!({ "message": "Saved filter deleted" })))
}

/// `abort_unless($savedFilter->user_id === $request->user()->id, 403)`.
fn owned_by(saved_filter: &SavedFilter, user: &User) -> laravel::Result<()> {
    if saved_filter.user_id == user.id {
        return Ok(());
    }

    Err(laravel::abort(403))
}

fn data(saved_filter: &SavedFilter) -> laravel::Result<Json<Value>> {
    Ok(Json(json!({ "data": saved_filter })))
}

/// `StoreSavedFilterRequest`'s `name`: `required|string|max:255`, unique among the user's.
// @parity form-request:App\Http\Requests\Api\StoreSavedFilterRequest
async fn name(user: &User, value: Option<&Value>, errors: &mut InvalidInput) -> laravel::Result<Option<String>> {
    let name = match value {
        None | Some(Value::Null) => {
            errors.add("name", "The name field is required.");
            return Ok(None);
        }
        Some(Value::String(name)) => name,
        Some(_) => {
            errors.add("name", "The name field must be a string.");
            return Ok(None);
        }
    };
    if name.chars().count() > 255 {
        errors.add("name", "The name field must not be greater than 255 characters.");
        return Ok(None);
    }
    let taken = SavedFilter::query()
        .filter(SavedFilter::user_id.eq(user.id) & SavedFilter::name.eq(name.as_str()))
        .exists()
        .await?;
    if taken {
        errors.add("name", "The name has already been taken.");
        return Ok(None);
    }

    Ok(Some(name.clone()))
}

/// `filters`: `required|array`, then the list's own rules on what it holds
/// ([`transaction_filters::validate_saved`]).
// @parity form-request:App\Http\Requests\Api\UpdateSavedFilterRequest
fn filters(value: Option<&Value>, errors: &mut InvalidInput) -> Option<Map<String, Value>> {
    let message = match value {
        Some(filters @ (Value::Array(_) | Value::Object(_))) if !is_empty(filters) => {
            return transaction_filters::validate_saved(filters, errors);
        }
        None | Some(Value::Null | Value::Array(_) | Value::Object(_)) => "The filters field is required.",
        Some(_) => "The filters field must be an array.",
    };
    errors.add("filters", message);

    None
}

fn is_empty(value: &Value) -> bool {
    match value {
        Value::Array(items) => items.is_empty(),
        Value::Object(entries) => entries.is_empty(),
        _ => false,
    }
}

/// The validated filters as the row stores them. Filters holding none of the keys the requests
/// validate leave PHP with `null` for a `NOT NULL` column, a server error, which this keeps.
fn stored(filters: Option<Map<String, Value>>) -> laravel::Result<Value> {
    filters.map(Value::Object).ok_or_else(|| {
        laravel::Error::msg("Column 'filters' cannot be null: no filter the request validates was sent.")
    })
}

/// `nullable|integer|min:1|max:36500`.
fn analysis_days(value: Option<&Value>) -> Result<Option<u32>, InvalidInput> {
    let mut errors = InvalidInput::new();
    let integer = match value {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::Number(number)) => number.as_i64().or_else(|| {
            number
                .as_f64()
                .filter(|float| float.fract() == 0.0)
                .and_then(|float| php_int(&float.to_string()))
        }),
        Some(Value::String(text)) => php_int(text),
        Some(Value::Bool(true)) => Some(1),
        Some(_) => None,
    };
    let Some(days) = integer else {
        errors.add("analysis_days", "The analysis days field must be an integer.");
        return Err(errors);
    };
    if days < 1 {
        errors.add("analysis_days", "The analysis days field must be at least 1.");
        return Err(errors);
    }
    if days > 36_500 {
        errors.add(
            "analysis_days",
            "The analysis days field must not be greater than 36500.",
        );
        return Err(errors);
    }

    Ok(u32::try_from(days).ok())
}
