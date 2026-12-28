//! `App\Http\Controllers\Api\SavedFilterController`: the transactions page's saved views, each a
//! named set of its filters with the analysis it opens with. Only their owner reads or changes
//! them, whatever space they were saved in.

use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::validation::InvalidInput;
use serde_json::{Value, json};

use crate::enums::AnalysisMode;
use crate::models::{SavedFilter, User};
use crate::rules::integer_input;
use crate::services::transaction_filters;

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
    let name = validated_name(&user, body.get("name"), &mut errors).await?;
    let filters = validated_filters(body.get("filters"), &mut errors);
    let (Some(name), Some(filters)) = (name, filters) else {
        return Err(errors.into());
    };
    if !errors.is_empty() {
        return Err(errors.into());
    }

    let filters = stored(filters)?;
    let saved_filter = create!(SavedFilter {
        user_id: user.id,
        name: name,
        filters: filters.clone(),
    })
    .await?;

    // PHP answers with the row as `create()` left it: what it wrote (the filters as validated,
    // not as MySQL reorders them) and its id, no analysis yet.
    let created = json!({
        "name": saved_filter.name,
        "filters": filters,
        "id": saved_filter.id,
    });

    Ok((StatusCode::CREATED, Json(json!({ "data": created }))).into_response())
}

/// Replaces the saved filter's filters; its name stays. The request is validated before the
/// owner is checked, as the form request runs before the controller.
// @parity route:PATCH /api/saved-filters/{savedFilter}
pub async fn update(
    Authenticated(user): Authenticated<User>,
    mut saved_filter: SavedFilter,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let body: Value = request.parse()?;
    let mut errors = InvalidInput::new();
    let filters = validated_filters(body.get("filters"), &mut errors);
    let Some(filters) = filters.filter(|_| errors.is_empty()) else {
        return Err(errors.into());
    };
    owned_by(&saved_filter, &user)?;

    let filters = stored(filters)?;
    update!(saved_filter {
        filters: filters.clone()
    })
    .await?;
    // Answered as validated, not as MySQL reorders them, like PHP's model in memory.
    saved_filter.filters = filters;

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
    let analysis_days = validated_analysis_days(body.get("analysis_days"))?;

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
    let analysis_mode = validated_analysis_mode(body.get("analysis_mode"))?;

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
async fn validated_name(
    user: &User,
    value: Option<&Value>,
    errors: &mut InvalidInput,
) -> laravel::Result<Option<String>> {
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
/// ([`transaction_filters::validate_saved`], whose errors also go to `errors`). Gives back
/// `validated('filters')`, `null` when it kept nothing.
// @parity form-request:App\Http\Requests\Api\UpdateSavedFilterRequest
fn validated_filters(value: Option<&Value>, errors: &mut InvalidInput) -> Option<Value> {
    let message = match value {
        Some(Value::Array(items)) if !items.is_empty() => "",
        Some(Value::Object(entries)) if !entries.is_empty() => "",
        None | Some(Value::Null | Value::Array(_) | Value::Object(_)) => "The filters field is required.",
        Some(_) => "The filters field must be an array.",
    };
    if !message.is_empty() {
        errors.add("filters", message);
        return None;
    }

    let kept = transaction_filters::validate_saved(value?, errors);
    Some(if kept.is_empty() {
        Value::Null
    } else {
        Value::Object(kept)
    })
}

/// The validated filters as the row stores them. When the request validated none, PHP stores
/// `null` in a `NOT NULL` column and fails with a server error, which this keeps.
fn stored(filters: Value) -> laravel::Result<Value> {
    if filters.is_null() {
        return Err(laravel::Error::msg(
            "Column 'filters' cannot be null: no filter the request validates was sent.",
        ));
    }

    Ok(filters)
}

/// `nullable|integer|min:1|max:36500`.
fn validated_analysis_days(value: Option<&Value>) -> Result<Option<u32>, InvalidInput> {
    let integer = match value {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::Number(number)) => number.as_i64().or_else(|| {
            number
                .as_f64()
                .filter(|float| float.fract() == 0.0)
                .and_then(|float| integer_input(&float.to_string()))
        }),
        Some(Value::String(text)) => integer_input(text),
        Some(Value::Bool(true)) => Some(1),
        Some(_) => None,
    };
    let message = match integer {
        None => "The analysis days field must be an integer.",
        Some(days) if days < 1 => "The analysis days field must be at least 1.",
        Some(days) if days > 36_500 => "The analysis days field must not be greater than 36500.",
        Some(days) => return Ok(u32::try_from(days).ok()),
    };

    Err(InvalidInput::new().with("analysis_days", message))
}

/// `nullable` and one of [`AnalysisMode`]'s values.
fn validated_analysis_mode(value: Option<&Value>) -> Result<Option<AnalysisMode>, InvalidInput> {
    let Some(value) = value.filter(|value| !value.is_null()) else {
        return Ok(None);
    };

    serde_json::from_value(value.clone())
        .map(Some)
        .map_err(|_| InvalidInput::new().with("analysis_mode", "The selected analysis mode is invalid."))
}
