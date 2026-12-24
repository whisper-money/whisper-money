//! `App\Services\Widgets\Gateway\WidgetDataGateway`: resolves the data a widget's manifest
//! declares, as the user. Each call is answered by the `/api/v1` handler of its endpoint, called in
//! process (never over HTTP, so neither the API's middleware nor its 60-a-minute limit run), and
//! answers what the API would: status and body alike, errors included. The same call twice within
//! one resolution is read once; each call made counts towards the gateway's own limit and is
//! recorded in `api_requests` as a `dashboard` one.

use std::collections::HashMap;
use std::pin::Pin;
use std::time::Duration;

use laravel::axum::body::Body;
use laravel::model::create;
use laravel::prelude::*;

use serde_json::{Map, Value, json};

use super::endpoints::{self, Endpoint};
use super::variables::DashboardVariables;
use crate::config::widgets::Widgets;
use crate::enums::ApiCredential;
use crate::http::api_v1::{ApiV1Error, routed_error_body};
use crate::http::handlers::api_v1::{
    accounts, achievements, analytics, automation_rules, balances, budgets, categories, labels, savings_goals, spaces,
    transaction_aggregates, transactions,
};
use crate::http::middleware::current_language;
use crate::http::validation_errors;
use crate::models::{ApiRequest, User};
use crate::rules::laravel_uuid;
use crate::support::rate_limiter::{self, Hit};

/// The gateway's own limiter, apart from the public API's.
const LIMITER: &str = "widget-gateway";

/// The most rows one API page holds, which a call reading a whole list reads at a time.
const PAGE: usize = 100;

/// What the API answers one call: its status and JSON body.
#[derive(Clone, Debug, PartialEq)]
pub struct Answer {
    pub status: u16,
    pub body: Value,
}

impl Answer {
    fn ok(body: Value) -> Self {
        Self { status: 200, body }
    }

    /// The JSON the widget runtime reads: `{"status": 200, "body": {...}}`.
    #[must_use]
    pub fn to_json(&self) -> Value {
        json!({ "status": self.status, "body": self.body })
    }
}

/// Every call of `data` (a validated manifest's, by key) answered as the API would answer it, in
/// the same order (`resolve()`).
///
/// # Errors
///
/// Fails when the limiter can't be read.
pub async fn resolve(
    user: &User,
    data: &[(String, Value)],
    variables: &DashboardVariables,
) -> laravel::Result<Vec<(String, Answer)>> {
    let mut answered: HashMap<String, Answer> = HashMap::new();
    let mut made = Vec::new();
    let mut result = Vec::with_capacity(data.len());

    for (key, call) in data {
        let name = call["endpoint"].as_str().unwrap_or_default();
        let params = variables.fill(call.get("params").unwrap_or(&Value::Array(Vec::new())));
        let read_all = call.get("paginate").and_then(Value::as_str) == Some("all");
        let identity = json!([name, sorted(&params), call.get("paginate")]).to_string();

        if !answered.contains_key(&identity) {
            let answer = answer(user, name, &params, read_all).await?;
            made.push((name.to_owned(), answer.status));
            answered.insert(identity.clone(), answer);
        }
        result.push((key.clone(), answered[&identity].clone()));
    }

    record(user, &made).await;

    Ok(result)
}

async fn answer(user: &User, name: &str, params: &Value, read_all: bool) -> laravel::Result<Answer> {
    let Some(endpoint) = endpoints::find(name) else {
        return Ok(failure(
            ApiV1Error::new(
                StatusCode::NOT_FOUND,
                "unknown_endpoint",
                format!("{name} is not available to widgets."),
            )
            .into_error(),
        ));
    };
    // A failure of the limiter is this call's alone, as PHP catches it with the call's own.
    let answered = match throttle(user).await {
        Ok(Some(throttled)) => Ok(throttled),
        Ok(None) => call(endpoint, user, params, read_all).await,
        Err(error) => Err(error),
    };

    Ok(answered.unwrap_or_else(failure))
}

/// One call, or the error the API would answer it with.
async fn call(endpoint: &Endpoint, user: &User, params: &Value, read_all: bool) -> laravel::Result<Answer> {
    let mut query = params.as_object().cloned().unwrap_or_default();
    let mut path = Vec::new();
    for name in endpoint.path_parameters() {
        let id = query.remove(name);
        match id
            .as_ref()
            .and_then(Value::as_str)
            .filter(|id| laravel_uuid(id).is_some())
        {
            Some(id) => path.push(id.to_owned()),
            None => laravel::abort!(404),
        }
    }

    if !read_all {
        return Ok(Answer::ok(handle(endpoint, user, &path, &query).await?));
    }

    let max_rows: usize = crate::parity::config("widgets.gateway.max_rows", || {
        usize::try_from(laravel::config().section::<Widgets>().gateway_max_rows).unwrap_or(0)
    })
    .await?;
    let mut rows: Vec<Value> = Vec::new();
    loop {
        let mut page_query = query.clone();
        page_query.insert("limit".to_owned(), json!(PAGE));
        if let Some(last) = rows.last().and_then(|row| row["id"].as_str()) {
            page_query.insert("starting_after".to_owned(), json!(last));
        }
        let page = handle(endpoint, user, &path, &page_query).await?;
        let page_rows = page["data"].as_array().cloned().unwrap_or_default();
        // A page with no row, or whose last row has no id to go on from, ends the listing.
        let continues = page_rows.last().is_some_and(|row| row["id"].is_string());
        rows.extend(page_rows);
        if page["has_more"] != Value::Bool(true) || !continues || rows.len() > max_rows {
            break;
        }
    }
    let truncated = rows.len() > max_rows;
    rows.truncate(max_rows);

    Ok(Answer::ok(json!({ "data": rows, "truncated": truncated })))
}

type BoxedHandler<'a> = Pin<Box<dyn Future<Output = laravel::Result<Json<Value>>> + Send + 'a>>;

/// The endpoint's `/api/v1` handler, called as the user with `query` as its query string.
// An endpoint of the registry with no handler here would answer `501`: every one has one.
async fn handle(
    endpoint: &Endpoint,
    user: &User,
    path: &[String],
    query: &Map<String, Value>,
) -> laravel::Result<Value> {
    let request = request(endpoint, path, query)?;
    let user = Authenticated(user.clone());
    let id = || Params(path.first().cloned().unwrap_or_default());
    // Each handler is boxed: inlined, their futures together outgrow the stack.
    let handled: BoxedHandler<'_> = match endpoint.name {
        "GET /spaces" => Box::pin(spaces::index(user)),
        "GET /accounts" => Box::pin(accounts::index(user, request)),
        "GET /accounts/{account}" => Box::pin(accounts::show(user, id(), request)),
        "GET /accounts/{account}/balances" => Box::pin(balances::index(user, id(), request)),
        "GET /transactions" => Box::pin(transactions::index(user, request)),
        "GET /transactions/{transaction}" => Box::pin(transactions::show(user, id(), request)),
        "GET /categories" => Box::pin(categories::index(user, request)),
        "GET /categories/{category}" => Box::pin(categories::show(user, id(), request)),
        "GET /labels" => Box::pin(labels::index(user, request)),
        "GET /labels/{label}" => Box::pin(labels::show(user, id(), request)),
        "GET /automation-rules" => Box::pin(automation_rules::index(user, request)),
        "GET /automation-rules/{automation_rule}" => Box::pin(automation_rules::show(user, id(), request)),
        "GET /budgets" => Box::pin(budgets::index(user, request)),
        "GET /budgets/{budget}" => Box::pin(budgets::show(user, id())),
        "GET /savings-goals" => Box::pin(savings_goals::index(user, request)),
        "GET /savings-goals/{savings_goal}" => Box::pin(savings_goals::show(user, id(), request)),
        "GET /achievements" => Box::pin(achievements::index(user)),
        "GET /analytics/cashflow" => Box::pin(analytics::cashflow(user, request)),
        "GET /analytics/net-worth" => Box::pin(analytics::net_worth(user, request)),
        "GET /analytics/spending-by-category" => Box::pin(analytics::spending_by_category(user, request)),
        "GET /analytics/spending-by-label" => Box::pin(analytics::spending_by_label(user, request)),
        "GET /analytics/credit-card-usage" => Box::pin(analytics::credit_card_usage(user)),
        "GET /analytics/monthly-savings" => Box::pin(analytics::monthly_savings(user)),
        "GET /analytics/aggregate" => Box::pin(transaction_aggregates::index(user, request)),
        name => {
            return Err(ApiV1Error::new(
                StatusCode::NOT_IMPLEMENTED,
                "not_implemented",
                format!("{name} is not available to widgets on this server yet."),
            )
            .into_error());
        }
    };
    let Json(body) = handled.await?;

    Ok(body)
}

/// The request the endpoint's handler would get over HTTP, never dispatched: the parameters go
/// through a query string, as `http_build_query()` writes it.
fn request(endpoint: &Endpoint, path: &[String], query: &Map<String, Value>) -> laravel::Result<Request> {
    let mut ids = path.iter();
    let concrete: String = endpoint
        .name
        .trim_start_matches("GET ")
        .split('/')
        .map(|segment| {
            if segment.starts_with('{') {
                ids.next().cloned().unwrap_or_default()
            } else {
                segment.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join("/");
    let mut uri = format!("/api/v1{concrete}");
    let query = http_build_query(query);
    if !query.is_empty() {
        uri = format!("{uri}?{query}");
    }

    let request = laravel::axum::http::Request::builder()
        .method("GET")
        .uri(uri)
        .header("accept", "application/json")
        .body(Body::empty())
        .map_err(|error| laravel::Error::msg(error.to_string()))?;

    Ok(Request::from_http(request))
}

/// PHP's `http_build_query()`: nulls left out, booleans as `1`/`0`, arrays as `key[sub]`.
fn http_build_query(query: &Map<String, Value>) -> String {
    fn add(pairs: &mut Vec<String>, key: &str, value: &Value) {
        match value {
            Value::Null => {}
            Value::Array(items) => {
                for (index, item) in items.iter().enumerate() {
                    add(pairs, &format!("{key}[{index}]"), item);
                }
            }
            Value::Object(entries) => {
                for (name, item) in entries {
                    add(pairs, &format!("{key}[{name}]"), item);
                }
            }
            scalar => pairs.push(format!("{}={}", encode(key), encode(&php_string(scalar)))),
        }
    }

    let mut pairs = Vec::new();
    for (key, value) in query {
        add(&mut pairs, key, value);
    }

    pairs.join("&")
}

/// A scalar as PHP's `(string)` writes it.
fn php_string(value: &Value) -> String {
    match value {
        Value::Bool(true) => "1".to_owned(),
        Value::Bool(false) => "0".to_owned(),
        Value::String(text) => text.clone(),
        Value::Number(number) => match number.as_f64() {
            Some(float) if number.is_f64() && float.fract() == 0.0 && float.abs() < 1e15 => format!("{float:.0}"),
            _ => number.to_string(),
        },
        _ => String::new(),
    }
}

fn encode(text: &str) -> String {
    text.bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' => (byte as char).to_string(),
            other => format!("%{other:02X}"),
        })
        .collect()
}

/// Count one call against the user's gateway limit, refusing it once spent.
async fn throttle(user: &User) -> laravel::Result<Option<Answer>> {
    let limit: u64 = crate::parity::config("widgets.gateway.calls_per_minute", || {
        u64::from(laravel::config().section::<Widgets>().gateway_calls_per_minute)
    })
    .await?;
    let key = format!("{LIMITER}:{}", user.id);
    let Hit::Throttled { retry_after, .. } = rate_limiter::attempt(&key, limit, Duration::from_secs(60)).await else {
        return Ok(None);
    };

    Ok(Some(failure(
        ApiV1Error::new(
            StatusCode::TOO_MANY_REQUESTS,
            "too_many_requests",
            format!("Too many widget data requests. Try again in {retry_after} seconds."),
        )
        .with("retry_after", retry_after)
        .into_error(),
    )))
}

/// The error the API would answer: Laravel's validation body, or the `/api/v1` error shape. An
/// unexpected error is reported and answered as the API's generic `500`, for this call only.
fn failure(error: laravel::Error) -> Answer {
    let status = error.status();
    if let Some(invalid) = error.downcast_ref::<laravel::validation::InvalidInput>() {
        let invalid = validation_errors::translated(invalid, &current_language());
        return Answer {
            status: status.as_u16(),
            body: json!({ "message": invalid.to_string(), "errors": invalid.errors() }),
        };
    }
    let answer = Answer {
        status: status.as_u16(),
        body: routed_error_body(&error),
    };
    if status.is_server_error() && error.downcast_ref::<ApiV1Error>().is_none() {
        laravel::report(error);
    }

    answer
}

/// One `api_requests` row per call made, all or none, as PHP's single insert. Never fails the
/// dashboard: usage stats are not worth it.
async fn record(user: &User, calls: &[(String, u16)]) {
    if calls.is_empty() {
        return;
    }
    let recorded = laravel::db::transaction(async |_| {
        // An endpoint the port does not serve (`501`) is no call the API made.
        for (endpoint, status) in calls.iter().filter(|(_, status)| *status != 501) {
            create!(ApiRequest {
                user_id: user.id,
                method: "GET",
                endpoint: route_name(endpoint),
                credential: ApiCredential::Dashboard,
                status: *status,
            })
            .await?;
        }

        Ok(())
    })
    .await;
    if let Err(error) = recorded {
        laravel::report(error);
    }
}

/// The name of the `/api/v1` route an endpoint stands for, as the API's usage metric stores it:
/// `GET /accounts/{account}/balances` is `api.v1.accounts.balances.index`. Only the path counts,
/// whatever the method; one no `GET` route has is stored as its URI (`routeName()`).
fn route_name(endpoint: &str) -> String {
    let path = endpoint.split_once(' ').map_or(endpoint, |(_, path)| path);
    if endpoints::find(&format!("GET {path}")).is_none() {
        return format!("api/v1{path}");
    }
    let path = path.trim_start_matches('/');
    let segments: Vec<&str> = path.split('/').collect();
    if segments.first() == Some(&"analytics") {
        return format!("api.v1.{}", segments.join("."));
    }
    let named: Vec<&str> = segments
        .iter()
        .copied()
        .filter(|segment| !segment.starts_with('{'))
        .collect();
    let action = if segments.last().is_some_and(|segment| segment.starts_with('{')) {
        "show"
    } else {
        "index"
    };

    format!("api.v1.{}.{action}", named.join("."))
}

/// `params` with every key sorted, so the same call is recognised however they are ordered.
fn sorted(params: &Value) -> Value {
    match params {
        Value::Object(entries) => {
            let mut keys: Vec<&String> = entries.keys().collect();
            keys.sort();
            Value::Object(
                keys.into_iter()
                    .map(|key| (key.clone(), sorted(&entries[key])))
                    .collect(),
            )
        }
        Value::Array(items) => Value::Array(items.iter().map(sorted).collect()),
        other => other.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The names PHP's route table gives every endpoint a widget may call.
    #[test]
    fn every_endpoint_is_recorded_under_its_api_route_name() {
        let names: Vec<String> = endpoints::ENDPOINTS
            .iter()
            .map(|endpoint| route_name(endpoint.name))
            .collect();

        assert_eq!(
            names,
            [
                "api.v1.spaces.index",
                "api.v1.accounts.index",
                "api.v1.accounts.show",
                "api.v1.accounts.balances.index",
                "api.v1.transactions.index",
                "api.v1.transactions.show",
                "api.v1.categories.index",
                "api.v1.categories.show",
                "api.v1.labels.index",
                "api.v1.labels.show",
                "api.v1.automation-rules.index",
                "api.v1.automation-rules.show",
                "api.v1.budgets.index",
                "api.v1.budgets.show",
                "api.v1.savings-goals.index",
                "api.v1.savings-goals.show",
                "api.v1.achievements.index",
                "api.v1.analytics.cashflow",
                "api.v1.analytics.net-worth",
                "api.v1.analytics.spending-by-category",
                "api.v1.analytics.spending-by-label",
                "api.v1.analytics.credit-card-usage",
                "api.v1.analytics.monthly-savings",
                "api.v1.analytics.aggregate",
            ]
        );
    }

    #[test]
    fn an_endpoint_that_is_not_registered_is_recorded_by_its_path() {
        assert_eq!(route_name("GET /users"), "api/v1/users");
        assert_eq!(
            route_name("DELETE /transactions/{transaction}"),
            "api.v1.transactions.show"
        );
        assert_eq!(route_name("get /accounts"), "api.v1.accounts.index");
    }
}
