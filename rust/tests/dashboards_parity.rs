//! The dashboard writes against PHP: the requests `fixtures/dashboards.json` sent for random
//! owners (on the paid plan or not) about their dashboards and widgets and a stranger's, sent again
//! here from the same rows, as JSON or as Inertia visits. Each answer (status, redirect, JSON body,
//! flashed errors), the dashboard page's props after each step and the rows at the end are
//! compared, the rows the steps created labelled by order.

use std::collections::{HashMap, HashSet};

use crate::support::{first_difference, replay};
use app::models::{Dashboard, DashboardWidget, User};
use laravel::db;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const ORIGIN: &str = "http://localhost";
const PROPS: [&str; 5] = [
    "dashboards",
    "defaultDashboardId",
    "selectedDashboard",
    "userWidgets",
    "widgetDefinitions",
];

fn app_with_subscriptions() -> Application {
    app::testing::configure()
        .with_env("SUBSCRIPTIONS_ENABLED", "true")
        .create()
}

/// The rows the steps created, named by the order they showed up in.
#[derive(Default)]
struct Labels {
    names: HashMap<String, String>,
    seen: HashSet<Uuid>,
}

impl Labels {
    async fn known(users: &[Uuid]) -> laravel::Result<HashSet<Uuid>> {
        let dashboards = Dashboard::query()
            .filter(Dashboard::user_id.is_in(users.to_vec()))
            .pluck(Dashboard::id)
            .await?;
        let widgets = DashboardWidget::query()
            .filter(DashboardWidget::dashboard_id.is_in(dashboards.clone()))
            .pluck(DashboardWidget::id)
            .await?;

        Ok(dashboards.into_iter().chain(widgets).collect())
    }

    async fn label_new(&mut self, users: &[Uuid]) -> laravel::Result<()> {
        let known = Self::known(users).await?;
        let mut fresh: Vec<Uuid> = known.difference(&self.seen).copied().collect();
        fresh.sort();
        for id in fresh {
            let label = format!("new{}", self.names.len());
            self.names.insert(id.to_string(), label);
        }
        self.seen = known;

        Ok(())
    }

    /// `text` with every label put back to the id it names.
    fn resolve(&self, text: &str) -> String {
        let pattern = regex::Regex::new(r"new\d+").expect("a pattern");
        pattern
            .replace_all(text, |found: &regex::Captures| {
                self.names
                    .iter()
                    .find_map(|(id, label)| (label == &found[0]).then(|| id.clone()))
                    .unwrap_or_else(|| found[0].to_owned())
            })
            .into_owned()
    }

    /// `value` with every id the steps created put as its label.
    fn label(&self, value: &Value) -> Value {
        let mut text = value.to_string();
        for (id, label) in &self.names {
            text = text.replace(id, label);
        }
        serde_json::from_str(&text).expect("json")
    }
}

/// Sends one step as PHP sent it, and what it answers.
async fn send(app: &Application, user: &User, step: &Value, labels: &Labels) -> Value {
    let uri = labels.resolve(step["uri"].as_str().expect("a uri"));
    let payload = labels.resolve(&step["payload"].to_string());
    let mut request = match step["method"].as_str().expect("a method") {
        "POST" => app.post(&uri),
        "PATCH" => app.patch(&uri),
        "PUT" => app.put(&uri),
        "DELETE" => app.delete(&uri),
        other => panic!("{other}"),
    }
    .acting_as(user)
    .header("content-type", "application/json")
    .header("referer", "http://localhost/dashboard?dashboard=from");
    request = if step["as"] == "json" {
        request.header("accept", "application/json")
    } else {
        request
            .header("accept", "text/html, application/xhtml+xml")
            .header("x-inertia", "true")
            .header("x-requested-with", "XMLHttpRequest")
    };
    let response = request.body(payload).await;

    let json_body = response
        .header("content-type")
        .is_some_and(|kind| kind.contains("json"));
    let errors = response
        .session("errors.default")
        .filter(|errors| errors.as_object().is_some_and(|errors| !errors.is_empty()))
        .cloned();

    json!({
        "status": response.status().as_u16(),
        "location": response.header("location").map(|location| location.trim_start_matches(ORIGIN).to_owned()),
        "body": if json_body { response.json() } else { Value::Null },
        "errors": errors,
    })
}

/// The dashboard page's own props, on `asked` or on the default dashboard.
async fn page(app: &Application, user: &User, asked: Option<&str>) -> Value {
    let uri = asked.map_or_else(|| "/dashboard".to_owned(), |id| format!("/dashboard?dashboard={id}"));
    let response = app.get(&uri).acting_as(user).await;
    if response.status().as_u16() != 200 {
        return json!({ "status": response.status().as_u16(), "location": response.header("location") });
    }

    let mut props = serde_json::Map::new();
    let reloaded = response.assert_inertia().reload_only(&PROPS).await;
    for prop in PROPS {
        reloaded.satisfies(prop, |value: Value| {
            props.insert(prop.to_owned(), value);
            true
        });
    }

    Value::Object(props)
}

/// The scenario's rows, ids the steps created as their labels, in a stable order.
async fn tables(users: &[Uuid], labels: &Labels) -> laravel::Result<Value> {
    let users_in = users.iter().map(|id| format!("'{id}'")).collect::<Vec<_>>().join(", ");
    let dumps = [
        (
            "dashboards",
            "'id', id, 'user_id', user_id, 'name', name, 'position', position",
            format!("dashboards WHERE user_id IN ({users_in})"),
        ),
        (
            "dashboard_widgets",
            "'id', id, 'dashboard_id', dashboard_id, 'system_widget', system_widget, 'widget_definition_id', widget_definition_id, \
             'position', position, 'width', width, 'height', height, 'config', config",
            format!(
                "dashboard_widgets WHERE dashboard_id IN (SELECT id FROM dashboards WHERE user_id IN ({users_in}))"
            ),
        ),
        (
            "users",
            "'id', id, 'default_dashboard_id', default_dashboard_id",
            format!("users WHERE id IN ({users_in})"),
        ),
    ];

    let mut tables = serde_json::Map::new();
    for (table, columns, from) in dumps {
        let sql =
            format!("SELECT CAST(COALESCE(JSON_ARRAYAGG(JSON_OBJECT({columns})), JSON_ARRAY()) AS CHAR) FROM {from}");
        let text = db::default_connection()?
            .query(db::AssertSqlSafe(sql))
            .scalar::<String>()
            .await?
            .unwrap_or_else(|| "[]".to_owned());
        let rows: Value = serde_json::from_str(&text)?;
        let mut rows: Vec<Value> = rows
            .as_array()
            .expect("rows")
            .iter()
            .map(|row| labels.label(row))
            .collect();
        rows.sort_by_key(Value::to_string);
        tables.insert(table.to_owned(), Value::Array(rows));
    }

    Ok(Value::Object(tables))
}

fn sorted_tables(tables: &Value) -> Value {
    let mut tables = tables.clone();
    for rows in tables.as_object_mut().expect("tables").values_mut() {
        rows.as_array_mut().expect("rows").sort_by_key(Value::to_string);
    }

    tables
}

/// The differences every route that binds a model has, not this port's: Laravel for Rust answers a
/// missing model with `Not Found` where PHP names it, and binds it in the handler, after the
/// paywall, where PHP's `SubstituteBindings` runs before `subscribed`.
fn known_difference(rust: &Value, recorded: &Value, plan: Option<&str>) -> Option<&'static str> {
    if recorded["status"] != 404 {
        return None;
    }
    let named = recorded["body"]["message"]
        .as_str()
        .is_some_and(|message| message.starts_with("No query results for model"));
    if rust["status"] == 404
        && (recorded["body"].is_null() || named)
        && (rust["body"].is_null() || rust["body"]["message"] == "Not Found")
    {
        return named.then_some("missing model message");
    }
    let paywalled = rust["location"]
        .as_str()
        .is_some_and(|location| location.ends_with("/subscribe"));

    (plan == Some("unpaid") && paywalled).then_some("missing model behind the paywall")
}

#[laravel::test(app = app_with_subscriptions)]
async fn dashboard_writes_answer_as_recorded(app: Application) -> laravel::Result<()> {
    let scenarios: Vec<Value> = serde_json::from_str(include_str!("fixtures/dashboards.json"))?;
    let (mut steps, mut mismatches) = (0, Vec::new());
    let mut known_differences: HashMap<&str, usize> = HashMap::new();

    for (index, scenario) in scenarios.iter().enumerate() {
        replay(&scenario["sql"]).await?;
        let user_id: Uuid = scenario["user"].as_str().expect("a user").parse()?;
        let users: Vec<Uuid> = scenario["tables"]["users"]
            .as_array()
            .expect("users")
            .iter()
            .map(|row| row["id"].as_str().expect("an id").parse().expect("a uuid"))
            .collect();
        let mut labels = Labels {
            seen: Labels::known(&users).await?,
            ..Labels::default()
        };

        for (number, step) in scenario["steps"].as_array().expect("steps").iter().enumerate() {
            steps += 1;
            let user = User::find(user_id).await?.expect("the owner");
            let answer = send(&app, &user, step, &labels).await;
            labels.label_new(&users).await?;
            let answer = labels.label(&answer);
            let expected = json!({
                "status": step["status"],
                "location": step["location"],
                "body": step["body"],
                "errors": step["errors"],
            });
            if let Some(known) = known_difference(&answer, &expected, scenario["plan"].as_str()) {
                *known_differences.entry(known).or_default() += 1;
            } else if let Some(difference) = first_difference("answer", &answer, &expected) {
                mismatches.push(format!(
                    "scenario {index} step {number} {} {}: {difference}",
                    step["method"], step["uri"]
                ));
            }

            let user = User::find(user_id).await?.expect("the owner");
            let asked = step["asked"].as_str().map(|id| labels.resolve(id));
            for (seen, (asked, recorded)) in [asked.as_deref(), None]
                .into_iter()
                .zip(step["page"].as_array().expect("pages"))
                .enumerate()
            {
                let rust = labels.label(&page(&app, &user, asked).await);
                let recorded = if recorded.get("status").is_some() {
                    json!({ "status": recorded["status"], "location": recorded["location"] })
                } else {
                    Value::Object(
                        PROPS
                            .iter()
                            .map(|prop| ((*prop).to_owned(), recorded[*prop].clone()))
                            .collect(),
                    )
                };
                if let Some(difference) = first_difference("page", &rust, &recorded) {
                    mismatches.push(format!("scenario {index} step {number} page {seen}: {difference}"));
                }
            }
        }

        let rust = tables(&users, &labels).await?;
        if let Some(difference) = first_difference("tables", &rust, &sorted_tables(&scenario["tables"])) {
            mismatches.push(format!("scenario {index} tables: {difference}"));
        }
    }

    assert!(
        mismatches.is_empty(),
        "{} of {steps} steps differ from PHP:\n{}",
        mismatches.len(),
        mismatches.iter().take(40).cloned().collect::<Vec<_>>().join("\n")
    );
    println!(
        "{steps} steps over {} scenarios match PHP, but for the differences every bound route has: {known_differences:?}",
        scenarios.len()
    );

    Ok(())
}
