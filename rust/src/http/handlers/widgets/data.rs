//! `WidgetDataController`: the data user widgets read, resolved server side from their saved
//! manifests as the signed-in user. Each call answers with the status and body `/api/v1` would give
//! it, so one failing call does not take the others down. Off the paid plan nothing is served
//! (403): the dashboard draws placeholders instead. Lazy calls are left out, and read one at a time
//! when the widget loads them.

use laravel::prelude::*;
use laravel::time::ToSpan;
use laravel::time::civil::Date;
use serde_json::{Map, Value, json};

use crate::enums::WidgetOrigin;
use crate::http::current_user;
use crate::http::handlers::api_v1::input::ApiInput;
use crate::models::{Dashboard, DashboardPolicy, DashboardWidget, User, WidgetDefinition, WidgetDefinitionPolicy};
use crate::rules::{RawInput, strict_day};
use crate::services::widgets::data;
use crate::services::widgets::gateway::Answer;
use crate::services::widgets::variables::DashboardVariables;

/// How long a range the dashboard may ask for, in years.
const MAX_RANGE_YEARS: i16 = 10;

/// The longest `params` a lazy call may send.
const MAX_PARAMS_LENGTH: usize = 4_000;

/// The signed-in user with the visit this request just counted, which the achievements they may
/// read include: `Authenticated` still holds the user as they were before it.
async fn visitor(request: &Request) -> laravel::Result<User> {
    current_user(request).await?.or_abort(401)
}

/// One widget's data, by the keys of its manifest's `data`.
// @parity route:GET /widgets/{widget}/data
pub async fn show(request: Request) -> laravel::Result<Json<Value>> {
    let user = visitor(&request).await?;
    let widget: WidgetDefinition = request.model("widget").await?;
    let input = query(&request);
    let variables = validated_range(&input, &user)?;
    user.authorize(WidgetDefinitionPolicy::read_data, &widget).await?;

    let mut data = data::data(&user, std::slice::from_ref(&widget), &variables, WidgetOrigin::Web).await?;

    Ok(Json(
        json!({ "revision": widget.revision, "data": by_key(data.remove(0)) }),
    ))
}

/// The data of every user widget on the dashboard, by widget id, in one go.
// @parity route:GET /dashboards/{dashboard}/widgets/data
pub async fn dashboard(request: Request) -> laravel::Result<Json<Value>> {
    let user = visitor(&request).await?;
    let dashboard: Dashboard = request.model("dashboard").await?;
    let input = query(&request);
    let variables = validated_range(&input, &user)?;
    user.authorize(DashboardPolicy::read_widget_data, &dashboard).await?;

    let placed = DashboardWidget::query()
        .filter(DashboardWidget::dashboard_id.eq(dashboard.id) & DashboardWidget::widget_definition_id.is_not_null())
        .pluck(DashboardWidget::widget_definition_id)
        .await?;
    let placed: Vec<_> = placed.into_iter().flatten().collect();
    let widgets = if placed.is_empty() {
        Vec::new()
    } else {
        WidgetDefinition::query()
            .filter(WidgetDefinition::id.is_in(placed))
            .get()
            .await?
    };
    let data = data::data(&user, &widgets, &variables, WidgetOrigin::Web).await?;

    let mut answered = Map::new();
    for (widget, calls) in widgets.iter().zip(data) {
        answered.insert(
            widget.id.to_string(),
            json!({ "revision": widget.revision, "data": by_key(calls) }),
        );
    }

    Ok(Json(json!({ "widgets": object_or_empty_list(answered) })))
}

/// One lazy call of a widget, loaded by the widget itself, with the params it passes merged over
/// the manifest's. Params the endpoint does not take are refused (`422`).
// @parity route:GET /widgets/{widget}/data/{key}
// @parity form-request:App\Http\Requests\Widgets\LoadLazyWidgetDataRequest
pub async fn lazy(Params((_, key)): Params<(String, String)>, request: Request) -> laravel::Result<Json<Value>> {
    let user = visitor(&request).await?;
    let widget: WidgetDefinition = request.model("widget").await?;
    let input = query(&request);
    let (variables, params) = validated_lazy(&input, &user)?;
    user.authorize(WidgetDefinitionPolicy::read_data, &widget).await?;

    let answer = data::load_lazy(&user, &widget, &key, &params, &variables).await?;

    Ok(Json(json!({
        "revision": widget.revision,
        "key": key,
        "status": answer.status,
        "body": answer.body,
    })))
}

/// The fields these requests read from the query string, as PHP parses it (`range[from]=…`),
/// trimmed and with blanks as `null`.
fn query(request: &Request) -> Value {
    let query = ApiInput::query(request);
    let mut input = Map::new();
    for field in ["range", "params"] {
        if let Some(value) = query.get(field) {
            input.insert(field.to_owned(), value.clone());
        }
    }

    Value::Object(input)
}

/// `WidgetDataRequest`: the dashboard's range, or the user's current month without one.
// @parity form-request:App\Http\Requests\Widgets\WidgetDataRequest
fn validated_range(input: &Value, user: &User) -> laravel::Result<DashboardVariables> {
    let mut errors = RawInput::default();
    let range = range(&mut errors, input);
    errors.validated(Some(()))?;

    Ok(variables_or_month(range, user))
}

/// `LoadLazyWidgetDataRequest`: the range, and the params the widget passes as a JSON object.
fn validated_lazy(input: &Value, user: &User) -> laravel::Result<(DashboardVariables, Map<String, Value>)> {
    let mut errors = RawInput::default();
    let range = range(&mut errors, input);
    let params = match input.get("params") {
        None => Some(Map::new()),
        Some(value) => params(&mut errors, value),
    };
    let params = errors.validated(params)?;

    Ok((variables_or_month(range, user), params))
}

/// The range the request sent, or the user's current month without one.
fn variables_or_month(range: Option<DashboardVariables>, user: &User) -> DashboardVariables {
    range.unwrap_or_else(|| DashboardVariables::for_month_of(user.local_today()))
}

/// `range: sometimes|array`, its `from` and `to` (`required_with:range|date_format:Y-m-d`, `to`
/// `after_or_equal:range.from`), and at most ten years between them. `None` without a range, or
/// with an invalid one (whose errors are in `errors`).
fn range(errors: &mut RawInput, input: &Value) -> Option<DashboardVariables> {
    let range = input.get("range")?;
    let mut valid = true;
    if !(range.is_object() || range.is_array()) {
        errors.reject("range", "The range field must be an array.");
        valid = false;
    }
    if range.is_null() {
        return None;
    }

    let from = day(errors, "range.from", range.get("from"));
    let to = day(errors, "range.to", range.get("to"));
    if let Some(to_text) = range.get("to").and_then(Value::as_str)
        && !after_or_equal(to_text, range.get("from"))
    {
        errors.reject(
            "range.to",
            "The range.to field must be a date after or equal to range.from.",
        );
        valid = false;
    }

    let (from, to) = (from?, to?);
    if !valid {
        return None;
    }
    if add_years_with_overflow(from, MAX_RANGE_YEARS).is_some_and(|limit| limit < to) {
        errors.reject(
            "range.to",
            &format!("The range can span at most {MAX_RANGE_YEARS} years."),
        );
        return None;
    }

    Some(DashboardVariables::new(from, to))
}

/// `required_with:range|date_format:Y-m-d`.
fn day(errors: &mut RawInput, field: &str, value: Option<&Value>) -> Option<Date> {
    let Some(value) = value.filter(|value| !value.is_null()) else {
        errors.reject(field, &format!("The {field} field is required when range is present."));
        return None;
    };
    let day = value.as_str().and_then(strict_day);
    if day.is_none() {
        errors.reject(field, &format!("The {field} field must match the format Y-m-d."));
    }

    day
}

/// `after_or_equal:range.from` on a field with `date_format:Y-m-d`: both read as
/// `DateTime::createFromFormat('!Y-m-d')` reads them, whose days and months may overflow; a `from`
/// that is missing passes.
fn after_or_equal(to: &str, from: Option<&Value>) -> bool {
    let Some(from) = from.filter(|from| !from.is_null()) else {
        return true;
    };

    match (overflowing_day(to), from.as_str().and_then(overflowing_day)) {
        (Some(to), Some(from)) => to >= from,
        _ => false,
    }
}

/// `DateTime::createFromFormat('!Y-m-d', $text)`: one to four digits of year, one or two of month
/// and day, which roll over into the next month or year (`2026-02-30` is March 2nd).
fn overflowing_day(text: &str) -> Option<Date> {
    let mut parts = text.splitn(3, '-');
    let (year, month, day) = (parts.next()?, parts.next()?, parts.next()?);
    let digits = |part: &str, most: usize| -> Option<i64> {
        (!part.is_empty() && part.len() <= most && part.bytes().all(|byte| byte.is_ascii_digit()))
            .then(|| part.parse().ok())
            .flatten()
    };
    let (year, month, day) = (digits(year, 4)?, digits(month, 2)?, digits(day, 2)?);
    let start = Date::new(i16::try_from(year).ok()?, 1, 1).ok()?;

    start
        .checked_add((month - 1).months())
        .ok()?
        .checked_add((day - 1).days())
        .ok()
}

/// Carbon's `addYears()`, which rolls February 29th over into March 1st on a common year. `None`
/// past the last year a `Date` holds, which no `Y-m-d` range reaches: PHP's limit is then out of
/// reach too.
fn add_years_with_overflow(day: Date, years: i16) -> Option<Date> {
    let year = day.year().checked_add(years)?;

    Date::new(year, day.month(), day.day())
        .or_else(|_| Date::new(year, 3, 1))
        .ok()
}

/// `params: sometimes|string|max:4000`, a JSON object of the endpoint's parameters.
fn params(errors: &mut RawInput, value: &Value) -> Option<Map<String, Value>> {
    if value.is_null() {
        errors.reject("params", "The params field must be a string.");
        errors.reject(
            "params",
            "The params must be a JSON object of the endpoint's parameters.",
        );
        return None;
    }
    let text = errors.text("params", value, MAX_PARAMS_LENGTH)?;
    match serde_json::from_str::<Value>(text) {
        Ok(Value::Object(entries)) if !is_php_list(&entries) => Some(entries),
        Ok(Value::Array(items)) if items.is_empty() => Some(Map::new()),
        _ => {
            errors.reject(
                "params",
                "The params must be a JSON object of the endpoint's parameters.",
            );
            None
        }
    }
}

/// Whether `json_decode($text, true)` makes a list of the object: keys `0`, `1`, `2`… in order.
fn is_php_list(entries: &Map<String, Value>) -> bool {
    !entries.is_empty() && entries.keys().enumerate().all(|(index, key)| *key == index.to_string())
}

/// The answers by key, as PHP's array of them encodes: an object, or `[]` with none.
fn by_key(answers: Vec<(String, Answer)>) -> Value {
    object_or_empty_list(
        answers
            .into_iter()
            .map(|(key, answer)| (key, answer.to_json()))
            .collect(),
    )
}

/// The entries as PHP encodes an array of them: an object, or `[]` when there are none.
fn object_or_empty_list(entries: Map<String, Value>) -> Value {
    if entries.is_empty() {
        json!([])
    } else {
        Value::Object(entries)
    }
}
