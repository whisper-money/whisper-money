//! Simulating on the forecast page: the requests `fixtures/forecast-simulations.json` made as
//! random users, made again over the same rows in one session. Each answer, the page after it and,
//! after a write, the user's lines must be the same.

use laravel::cache;
use laravel::db;
use laravel::http::client as http;
use laravel::queue;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

use crate::support::{first_difference, replay, whole_floats_as_integers};
use app::features;
use app::models::{ForecastItem, User};

const PROPS: [&str; 3] = ["simulation", "forecast", "projectionInput"];

fn with_subscriptions() -> Application {
    app::testing::configure()
        .with_env("SUBSCRIPTIONS_ENABLED", "true")
        // The recorder's session outlives the days it lets pass.
        .with_env("SESSION_LIFETIME", "1000000")
        .create()
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().expect(key)
}

/// What `line` reads from every row of `from`, in order.
async fn lines(line: &str, from: &str) -> laravel::Result<Vec<String>> {
    let sql = format!("select cast(coalesce(json_arrayagg(concat_ws('|', {line})), json_array()) as char) from {from}");
    let text = db::default_connection()?
        .query(db::AssertSqlSafe(sql))
        .scalar::<String>()
        .await?
        .unwrap_or_default();

    Ok(serde_json::from_str(&text)?)
}

/// The user's lines, with their amounts and the occurrences changed.
async fn state(user: &User) -> laravel::Result<Value> {
    let owned = format!("user_id = '{}'", user.id);
    let of_theirs = format!("forecast_item_id in (select id from forecast_items where {owned})");

    Ok(json!({
        "items": lines(
            "id, account_id, coalesce(destination_account_id, '-'), destination_external, coalesce(category_id, '-'), \
             name, kind, frequency, anchor_date, coalesce(ends_on, '-'), source, confidence, date_window_days, \
             amount_tolerance, coalesce(json_extract(match_rules_json, '$.*'), '-'), coalesce(date(archived_at), '-')",
            &format!("forecast_items where {owned}"),
        ).await?,
        "versions": lines(
            "forecast_item_id, effective_from, amount",
            &format!("forecast_item_versions where {of_theirs}"),
        ).await?,
        "overrides": lines(
            "forecast_item_id, occurrence_date, coalesce(amount, '-'), coalesce(moved_to, '-'), skipped",
            &format!("forecast_item_overrides where {of_theirs}"),
        ).await?,
    }))
}

/// The lines of each part of a state in one order.
fn sorted(mut state: Value) -> Value {
    for (_, lines) in state.as_object_mut().into_iter().flatten() {
        lines.as_array_mut().expect("lines").sort_by_key(Value::to_string);
    }

    state
}

async fn line_ids(user: &User) -> laravel::Result<Vec<Uuid>> {
    let lines = ForecastItem::query()
        .filter(ForecastItem::user_id.eq(user.id))
        .get()
        .await?;

    Ok(lines.iter().map(|line| line.id).collect())
}

/// The ids the recording gave the lines it stored, with the ones the same lines got here.
#[derive(Default)]
struct Created(Vec<(String, String)>);

impl Created {
    fn to_rust(&self, text: &str) -> String {
        self.0
            .iter()
            .fold(text.to_owned(), |text, (recorded, rust)| text.replace(recorded, rust))
    }

    fn to_recorded(&self, value: &Value) -> Value {
        let text = self
            .0
            .iter()
            .fold(value.to_string(), |text, (recorded, rust)| text.replace(rust, recorded));

        serde_json::from_str(&text).expect("the same JSON")
    }
}

#[laravel::test(app = with_subscriptions)]
async fn simulating_answers_as_recorded(app: Application) -> laravel::Result<()> {
    // No rate is ever fetched: the recording had none but those stored either.
    let _rates = http::fake().with("*", http::response().status(404));
    let _queue = queue::fake();
    let worlds: Vec<Value> = serde_json::from_str(include_str!("fixtures/forecast-simulations.json"))?;
    let mut mismatches = Vec::new();
    let mut compared = 0;

    for (index, world) in worlds.iter().enumerate() {
        replay(&world["sql"]).await?;
        let user = User::find_or_fail(text(world, "user").parse::<Uuid>()?).await?;
        // Tests keep the flags in memory, not in the table the world brings.
        user.features().activate(features::forecast).await?;
        let mut created = Created::default();
        let mut last = None;

        for (number, step) in world["steps"].as_array().expect("steps").iter().enumerate() {
            app.travel_to(text(step, "now").parse::<Timestamp>()?);
            cache::flush().await?;
            compared += 1;
            let path = created.to_rust(text(step, "path"));
            let before = line_ids(&user).await?;
            let mut rust = json!({ "answer": null, "state": null, "page": null });

            let request = match text(step, "method") {
                "POST" => Some(app.post(&path)),
                "DELETE" => Some(app.delete(&path)),
                "SQL" => {
                    db::default_connection()?
                        .query(db::AssertSqlSafe(path.clone()))
                        .unprepared()
                        .await?;
                    None
                }
                _ => None,
            };
            if let Some(mut request) = request {
                if let Some(last) = &last {
                    request = request.with_cookies_from(last);
                }
                let content_type = if step["form"] == true {
                    "application/x-www-form-urlencoded"
                } else {
                    "application/json"
                };
                let response = request
                    .acting_as(&user)
                    .header("content-type", content_type)
                    .header("accept", "application/json")
                    .header("referer", "http://localhost/forecast")
                    .body(created.to_rust(text(step, "body")))
                    .await;
                let status = response.status().as_u16();
                let errors = if status == 422 {
                    response.json()["errors"].clone()
                } else {
                    Value::Null
                };
                rust["answer"] = json!({ "status": status, "errors": errors });
                last = Some(response);

                let new = line_ids(&user).await?.into_iter().find(|id| !before.contains(id));
                if let (Some(rust), Some(recorded)) = (new, step["created"].as_str()) {
                    created.0.push((recorded.to_owned(), rust.to_string()));
                }
                rust["state"] = sorted(created.to_recorded(&state(&user).await?));
            }

            let view = created.to_rust(text(step, "view"));
            let mut request = app.get(&view);
            if let Some(last) = &last {
                request = request.with_cookies_from(last);
            }
            let response = request
                .acting_as(&user)
                .header("x-inertia", "true")
                .header("x-inertia-partial-component", "forecast/index")
                .header("x-inertia-partial-data", PROPS.join(","))
                .await;
            rust["pageStatus"] = response.status().as_u16().into();
            if response.status().is_success() {
                let props = response.json()["props"].clone();
                let mut page: Value = PROPS
                    .iter()
                    .map(|prop| ((*prop).to_owned(), props[*prop].clone()))
                    .collect::<serde_json::Map<_, _>>()
                    .into();
                whole_floats_as_integers(&mut page);
                rust["page"] = created.to_recorded(&page);
            }
            last = Some(response);

            let mut recorded = json!({
                "answer": step["answer"], "pageStatus": step["pageStatus"], "page": step["page"],
                "state": sorted(step["state"].clone()),
            });
            whole_floats_as_integers(&mut recorded["page"]);
            if let Some(difference) = first_difference("", &rust, &recorded) {
                mismatches.push(format!(
                    "#{index}.{number} {} {path} {} {view}: {}",
                    text(step, "method"),
                    text(step, "body"),
                    difference.chars().take(400).collect::<String>()
                ));
            }
        }
    }

    assert_eq!(compared, 400);
    assert!(
        mismatches.is_empty(),
        "{} mismatches:\n{}",
        mismatches.len(),
        mismatches.iter().take(40).cloned().collect::<Vec<_>>().join("\n")
    );

    Ok(())
}
