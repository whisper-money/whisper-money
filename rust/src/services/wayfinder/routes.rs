//! The routes the frontend knows, and what it calls them.
//!
//! The pages import their URLs by the names PHP gives its routes, `@/routes/accounts` and
//! `@/actions/App/Http/Controllers/AccountController`, which Rust's routes don't have. So
//! `resources/wayfinder/routes.txt` lists them, a line per route, in PHP's order:
//!
//! ```text
//! GET|HEAD /accounts/{account:id} accounts.show App\Http\Controllers\AccountController@show
//! ```
//!
//! A parameter bound to a model names its key, with the key's type unless it's a string
//! (`{token:id:number}`), and a route without a name has a `-`. Until the cutover
//! `scripts/wayfinder-routes.php` writes the file; from then on, add a line for each new route a
//! page links to.

use std::collections::HashMap;

use laravel::routing::{RouteInfo, RouteTable};

const ROUTES: &str = include_str!("../../../resources/wayfinder/routes.txt");

/// The routes of the list that Rust's table hasn't, by URI: drop each one here once it's ported.
pub const NOT_IN_THE_TABLE: [&str; 17] = [
    // Answered by the framework before routing.
    "/up",
    // Answered by the wildcard route of the page, since a parameter must fill its segment.
    "/documentation/{slug}.md",
    "/compare/{slug}.md",
    "/comparativa/{slug}.md",
    // Redirected for every method in PHP, only for `GET` here.
    "/settings",
    // Still to port.
    "/",
    "/.well-known/openai-apps-challenge",
    "/design-system",
    "/settings/budgets",
    "/forecast/simulation",
    "/forecast/simulation/apply",
    "/forecast/simulation/keep",
    "/forecast/simulation/items/{item}",
    "/forecast/simulation/items/{item}/keep",
    "/settings/billing/monthly-switch",
    "/settings/billing/cancellation/{cancellationSurveyResponse}/switch-to-monthly",
    "/subscribe/second-offer/backlog",
];

#[derive(Clone, Debug)]
pub struct Route {
    /// In lower case, in the order PHP declares them.
    pub methods: Vec<String>,
    pub uri: String,
    pub parameters: Vec<Parameter>,
    pub name: Option<String>,
    /// The controller's class, or `None` for a closure.
    pub controller: Option<String>,
    /// The controller's method, or `None` for an invokable controller.
    pub action: Option<String>,
    /// The Rust handler, when the table has the route.
    pub handler: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Parameter {
    pub name: String,
    /// The key of the model it's bound to, and the key's TypeScript type.
    pub key: Option<(String, String)>,
}

/// The routes of the list.
///
/// # Errors
///
/// Fails when `table` lacks one of them: the pages would link to a URL that nothing answers.
pub fn known_to_the_frontend(table: &RouteTable) -> laravel::Result<Vec<Route>> {
    let handlers = table
        .iter()
        .flat_map(|route| route.methods.iter().map(move |method| (key(method, &route.uri), route)))
        .collect::<HashMap<_, &RouteInfo>>();
    let mut routes = Vec::new();
    let mut missing = Vec::new();

    for line in ROUTES.lines() {
        let mut route = parse(line).ok_or_else(|| laravel::Error::msg(format!("routes.txt: can't read `{line}`")))?;
        let answered = route
            .methods
            .iter()
            .map(|method| handlers.get(&key(method, &route.uri)))
            .collect::<Option<Vec<_>>>();
        match answered {
            Some(answered) => route.handler = answered.first().map(|answered| answered.handler.clone()),
            None if NOT_IN_THE_TABLE.contains(&route.uri.as_str()) => {}
            None => missing.push(line),
        }
        routes.push(route);
    }

    if missing.is_empty() {
        return Ok(routes);
    }

    Err(laravel::Error::msg(format!(
        "resources/wayfinder/routes.txt lists routes this app doesn't have. Port them, or add them to \
         NOT_IN_THE_TABLE (src/services/wayfinder/routes.rs):\n{}",
        missing.join("\n")
    )))
}

/// A route by its method and the shape of its URI: the parameters' names may differ from PHP's.
fn key(method: &str, uri: &str) -> String {
    let segments = uri
        .split('/')
        .map(|segment| {
            if segment.starts_with('{') && segment.ends_with('}') {
                "{}"
            } else {
                segment
            }
        })
        .collect::<Vec<_>>();

    format!("{} {}", method.to_ascii_uppercase(), segments.join("/"))
}

fn parse(line: &str) -> Option<Route> {
    let [methods, uri, name, action] = line.split(' ').collect::<Vec<_>>().try_into().ok()?;
    let (uri, parameters) = parse_uri(uri)?;
    let (controller, action) = match action.split_once('@') {
        Some((controller, action)) => (Some(controller), Some(action)),
        None if action == "Closure" => (None, None),
        None => (Some(action), None),
    };

    Some(Route {
        methods: methods.split('|').map(str::to_ascii_lowercase).collect(),
        uri,
        parameters,
        name: (name != "-").then(|| name.to_owned()),
        controller: controller.map(str::to_owned),
        action: action.map(str::to_owned),
        handler: None,
    })
}

/// The URI without the bindings, and its parameters. No route of the list has an optional one.
fn parse_uri(annotated: &str) -> Option<(String, Vec<Parameter>)> {
    let mut parts = annotated.split('{');
    let mut uri = parts.next()?.to_owned();
    let mut parameters = Vec::new();

    for part in parts {
        let (parameter, rest) = part.split_once('}')?;
        let mut parameter = parameter.split(':');
        let name = parameter.next().filter(|name| !name.ends_with('?'))?.to_owned();
        let key = parameter.next().map(str::to_owned);
        let key_type = parameter.next().unwrap_or("string").to_owned();

        uri += &format!("{{{name}}}{rest}");
        parameters.push(Parameter {
            name,
            key: key.map(|key| (key, key_type)),
        });
    }

    Some((uri, parameters))
}
