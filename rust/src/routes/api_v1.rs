//! `routes/api-v1.php`: the public API, mounted at `/api/v1` under the stateless `api-v1` group.

use laravel::http::{Method, MiddlewareGroup};
use laravel::prelude::*;

use crate::http::handlers::api_v1::{
    accounts, achievements, analytics, automation_rule_applications, automation_rules, balances, budgets, categories,
    labels, open_api, savings_goals, spaces, transaction_aggregates, transaction_labels, transaction_splits,
    transactions,
};
use crate::http::middleware::{
    authenticate_api_request, ensure_api_access, handle_idempotency_key, read_json_bodies_as_php, record_api_request,
    reject_malformed_api_ids, throttle_api_requests_by_ip, throttle_api_spec, throttle_api_v1,
};

/// The route names PHP gives the endpoints, which the usage metric records: `(method, uri, name)`.
const ENDPOINTS: &[(&str, &str, &str)] = &[
    ("GET", "/api/v1/spaces", "api.v1.spaces.index"),
    ("GET", "/api/v1/accounts", "api.v1.accounts.index"),
    ("POST", "/api/v1/accounts", "api.v1.accounts.store"),
    ("GET", "/api/v1/accounts/{account}", "api.v1.accounts.show"),
    ("PATCH", "/api/v1/accounts/{account}", "api.v1.accounts.update"),
    (
        "GET",
        "/api/v1/accounts/{account}/balances",
        "api.v1.accounts.balances.index",
    ),
    (
        "POST",
        "/api/v1/accounts/{account}/balances",
        "api.v1.accounts.balances.store",
    ),
    ("GET", "/api/v1/transactions", "api.v1.transactions.index"),
    ("POST", "/api/v1/transactions", "api.v1.transactions.store"),
    ("GET", "/api/v1/transactions/{transaction}", "api.v1.transactions.show"),
    (
        "PATCH",
        "/api/v1/transactions/{transaction}",
        "api.v1.transactions.update",
    ),
    (
        "DELETE",
        "/api/v1/transactions/{transaction}",
        "api.v1.transactions.destroy",
    ),
    (
        "PUT",
        "/api/v1/transactions/{transaction}/labels",
        "api.v1.transactions.labels.update",
    ),
    (
        "POST",
        "/api/v1/transactions/{transaction}/split",
        "api.v1.transactions.split",
    ),
    (
        "POST",
        "/api/v1/transactions/{transaction}/merge-splits",
        "api.v1.transactions.merge-splits",
    ),
    ("GET", "/api/v1/categories", "api.v1.categories.index"),
    ("POST", "/api/v1/categories", "api.v1.categories.store"),
    ("GET", "/api/v1/categories/{category}", "api.v1.categories.show"),
    ("PATCH", "/api/v1/categories/{category}", "api.v1.categories.update"),
    ("DELETE", "/api/v1/categories/{category}", "api.v1.categories.destroy"),
    ("GET", "/api/v1/labels", "api.v1.labels.index"),
    ("POST", "/api/v1/labels", "api.v1.labels.store"),
    ("GET", "/api/v1/labels/{label}", "api.v1.labels.show"),
    ("PATCH", "/api/v1/labels/{label}", "api.v1.labels.update"),
    ("DELETE", "/api/v1/labels/{label}", "api.v1.labels.destroy"),
    ("GET", "/api/v1/automation-rules", "api.v1.automation-rules.index"),
    ("POST", "/api/v1/automation-rules", "api.v1.automation-rules.store"),
    (
        "GET",
        "/api/v1/automation-rules/{automation_rule}",
        "api.v1.automation-rules.show",
    ),
    (
        "PATCH",
        "/api/v1/automation-rules/{automation_rule}",
        "api.v1.automation-rules.update",
    ),
    (
        "DELETE",
        "/api/v1/automation-rules/{automation_rule}",
        "api.v1.automation-rules.destroy",
    ),
    (
        "POST",
        "/api/v1/automation-rules/{automation_rule}/apply",
        "api.v1.automation-rules.apply",
    ),
    ("GET", "/api/v1/budgets", "api.v1.budgets.index"),
    ("POST", "/api/v1/budgets", "api.v1.budgets.store"),
    ("GET", "/api/v1/budgets/{budget}", "api.v1.budgets.show"),
    ("PATCH", "/api/v1/budgets/{budget}", "api.v1.budgets.update"),
    ("DELETE", "/api/v1/budgets/{budget}", "api.v1.budgets.destroy"),
    ("GET", "/api/v1/savings-goals", "api.v1.savings-goals.index"),
    ("POST", "/api/v1/savings-goals", "api.v1.savings-goals.store"),
    (
        "GET",
        "/api/v1/savings-goals/{savings_goal}",
        "api.v1.savings-goals.show",
    ),
    (
        "PATCH",
        "/api/v1/savings-goals/{savings_goal}",
        "api.v1.savings-goals.update",
    ),
    ("GET", "/api/v1/analytics/cashflow", "api.v1.analytics.cashflow"),
    ("GET", "/api/v1/analytics/net-worth", "api.v1.analytics.net-worth"),
    (
        "GET",
        "/api/v1/analytics/spending-by-category",
        "api.v1.analytics.spending-by-category",
    ),
    (
        "GET",
        "/api/v1/analytics/spending-by-label",
        "api.v1.analytics.spending-by-label",
    ),
    (
        "GET",
        "/api/v1/analytics/credit-card-usage",
        "api.v1.analytics.credit-card-usage",
    ),
    (
        "GET",
        "/api/v1/analytics/monthly-savings",
        "api.v1.analytics.monthly-savings",
    ),
    ("GET", "/api/v1/analytics/aggregate", "api.v1.analytics.aggregate"),
    ("GET", "/api/v1/achievements", "api.v1.achievements.index"),
    #[cfg(feature = "test-hooks")]
    ("POST", "/api/v1/_test/echo", "api.v1._test.echo"),
    #[cfg(feature = "test-hooks")]
    ("GET", "/api/v1/_test/space", "api.v1._test.space"),
    #[cfg(feature = "test-hooks")]
    ("GET", "/api/v1/_test/boom", "api.v1._test.boom"),
];

/// The `api-v1` middleware group, in PHP's order.
// @parity middleware:group:api-v1 partial
// Partial: OAuth bearer tokens (D8).
pub fn group() -> MiddlewareGroup {
    MiddlewareGroup::new()
        .with(reject_malformed_api_ids)
        .with(throttle_api_requests_by_ip)
        .with(authenticate_api_request)
        .with(record_api_request)
        .with(throttle_api_v1)
        .with(ensure_api_access)
        .with(read_json_bodies_as_php)
        .with(handle_idempotency_key)
}

/// The routes under `/api/v1`, relative to the `api` group's `/api` prefix.
pub fn routes(route: &mut Router) {
    // Public, outside the group and its bearer auth: throttled per IP instead.
    route
        .get("/v1/openapi.json", open_api::show)
        .middleware(throttle_api_spec);

    route.prefix("/v1").middleware(group()).group(|route| {
        route.get("/spaces", spaces::index);

        route.get("/accounts", accounts::index);
        route.post("/accounts", accounts::store);
        route.get("/accounts/{account}", accounts::show);
        route.patch("/accounts/{account}", accounts::update);
        route.get("/accounts/{account}/balances", balances::index);
        route.post("/accounts/{account}/balances", balances::store);

        route.get("/transactions", transactions::index);
        route.post("/transactions", transactions::store);
        route.get("/transactions/{transaction}", transactions::show);
        route.patch("/transactions/{transaction}", transactions::update);
        route.delete("/transactions/{transaction}", transactions::destroy);
        route.put("/transactions/{transaction}/labels", transaction_labels::update);
        route.post("/transactions/{transaction}/split", transaction_splits::store);
        route.post("/transactions/{transaction}/merge-splits", transaction_splits::destroy);

        route.get("/categories", categories::index);
        route.post("/categories", categories::store);
        route.get("/categories/{category}", categories::show);
        route.patch("/categories/{category}", categories::update);
        route.delete("/categories/{category}", categories::destroy);

        route.get("/labels", labels::index);
        route.post("/labels", labels::store);
        route.get("/labels/{label}", labels::show);
        route.patch("/labels/{label}", labels::update);
        route.delete("/labels/{label}", labels::destroy);

        route.get("/automation-rules", automation_rules::index);
        route.post("/automation-rules", automation_rules::store);
        route.get("/automation-rules/{automation_rule}", automation_rules::show);
        route.patch("/automation-rules/{automation_rule}", automation_rules::update);
        route.delete("/automation-rules/{automation_rule}", automation_rules::destroy);
        route.post(
            "/automation-rules/{automation_rule}/apply",
            automation_rule_applications::store,
        );

        route.get("/budgets", budgets::index);
        route.post("/budgets", budgets::store);
        route.get("/budgets/{budget}", budgets::show);
        route.patch("/budgets/{budget}", budgets::update);
        route.delete("/budgets/{budget}", budgets::destroy);
        route.get("/savings-goals", savings_goals::index);
        route.post("/savings-goals", savings_goals::store);
        route.get("/savings-goals/{savings_goal}", savings_goals::show);
        route.patch("/savings-goals/{savings_goal}", savings_goals::update);

        route.get("/analytics/cashflow", analytics::cashflow);
        route.get("/analytics/net-worth", analytics::net_worth);
        route.get("/analytics/spending-by-category", analytics::spending_by_category);
        route.get("/analytics/spending-by-label", analytics::spending_by_label);
        route.get("/analytics/credit-card-usage", analytics::credit_card_usage);
        route.get("/analytics/monthly-savings", analytics::monthly_savings);
        route.get("/analytics/aggregate", transaction_aggregates::index);
        route.get("/achievements", achievements::index);

        #[cfg(feature = "test-hooks")]
        {
            use crate::http::handlers::api_v1::test_routes;

            route.post("/_test/echo", test_routes::echo);
            route.get("/_test/space", test_routes::space);
            route.get("/_test/boom", test_routes::boom);
        }
    });
}

/// The name PHP gives the route, or its URI as PHP falls back to it. A `HEAD` is the `GET` route's.
#[must_use]
pub fn endpoint(method: &Method, uri: &str) -> String {
    let method = if *method == Method::HEAD { &Method::GET } else { method };

    ENDPOINTS
        .iter()
        .find(|(candidate, path, _)| *candidate == method.as_str() && *path == uri)
        .map_or_else(
            || uri.trim_start_matches('/').to_owned(),
            |(_, _, name)| (*name).to_owned(),
        )
}
