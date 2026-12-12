//! The forecast writers against PHP: the steps `fixtures/forecast-writers-by-php.php` took on
//! random users' lines (typed and confirmed lines, one occurrence or the following changed,
//! reschedules, archives, drift suggestions accepted, the edit window, start over), taken again
//! here from the same rows at the same instants, each step's result and the user's forecast
//! tables at the end compared, the lines the steps created labelled by order.

use std::collections::HashMap;

use app::enums::ForecastFrequency;
use app::models::{ForecastItem, User};
use app::services::forecast::item_writer::{self, NewForecastLine};
use app::services::forecast::suggestions::ForecastCandidate;
use app::services::forecast::{calendar, drift, edit_window, line_writer, start_over};
use laravel::db;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::Date;
use serde_json::{Value, json};
use support::{first_difference, replay};

mod support;

fn app_with_subscriptions() -> Application {
    app::testing::configure()
        .with_env("SUBSCRIPTIONS_ENABLED", "true")
        .create()
}

fn uuid(value: &Value) -> Uuid {
    value.as_str().expect("an id").parse().expect("a uuid")
}

fn optional_uuid(value: &Value) -> Option<Uuid> {
    value.as_str().map(|id| id.parse().expect("a uuid"))
}

fn date(value: &Value) -> Date {
    value.as_str().expect("a date").parse().expect("a date")
}

fn optional_date(value: &Value) -> Option<Date> {
    value.as_str().map(|day| day.parse().expect("a date"))
}

fn enumerated<T: serde::de::DeserializeOwned>(value: &Value) -> T {
    serde_json::from_value(value.clone()).expect("an enum case")
}

/// The lines the steps created (or changed in place), named by the order they showed up in.
#[derive(Default)]
struct Labels(HashMap<Uuid, String>);

impl Labels {
    fn label(&self, id: Uuid) -> Value {
        self.0.get(&id).map_or_else(|| json!(id), |label| json!(label))
    }

    fn register(&mut self, id: Uuid) -> Value {
        let next = format!("new{}", self.0.len());
        json!(self.0.entry(id).or_insert(next))
    }

    fn resolve(&self, reference: &Value) -> Uuid {
        let name = reference.as_str().expect("a reference");
        self.0
            .iter()
            .find_map(|(id, label)| (label == name).then_some(*id))
            .unwrap_or_else(|| name.parse().expect("a uuid"))
    }
}

fn candidate(value: &Value) -> ForecastCandidate {
    ForecastCandidate {
        kind: enumerated(&value["kind"]),
        account_id: uuid(&value["account"]),
        currency_code: value["currency"].as_str().expect("a currency").to_owned(),
        name: value["name"].as_str().expect("a name").to_owned(),
        fingerprint: value["fingerprint"].as_str().map(str::to_owned),
        category_id: optional_uuid(&value["category"]),
        frequency: enumerated(&value["frequency"]),
        amount: value["amount"].as_i64().expect("an amount"),
        amount_tolerance: value["tolerance"].as_i64().expect("a tolerance"),
        anchor_day: i8::try_from(value["anchorDay"].as_i64().expect("a day")).expect("a day"),
        next_date: date(&value["nextDate"]),
        last_charged_on: date(&value["lastChargedOn"]),
        confidence: enumerated(&value["confidence"]),
        transaction_ids: value["transactions"]
            .as_array()
            .expect("charges")
            .iter()
            .map(uuid)
            .collect(),
        destination_account_id: optional_uuid(&value["destination"]),
        destination_unknown: value["unknown"].as_bool().expect("a flag"),
    }
}

fn new_line(line: &Value) -> NewForecastLine {
    NewForecastLine {
        account_id: uuid(&line["account"]),
        name: line["name"].as_str().expect("a name").to_owned(),
        amount: line["amount"].as_i64().expect("an amount"),
        frequency: enumerated(&line["frequency"]),
        anchor_date: date(&line["anchor"]),
        ends_on: optional_date(&line["endsOn"]),
        category_id: optional_uuid(&line["category"]),
        destination_account_id: optional_uuid(&line["destination"]),
        destination_external: line["external"].as_bool().expect("a flag"),
        source: enumerated(&line["source"]),
        fingerprint: line["fingerprint"].as_str().map(str::to_owned),
        amount_tolerance: line["tolerance"].as_i64(),
        match_rules: line.get("rules").filter(|rules| !rules.is_null()).cloned(),
    }
}

/// Takes one step as PHP took it, and what it answers.
async fn step(user: &User, space_id: Uuid, step: &Value, labels: &mut Labels) -> laravel::Result<Value> {
    Ok(match step["op"].as_str().expect("an op") {
        "create" => {
            let created = item_writer::create(user, space_id, new_line(&step["line"])).await?;
            labels.register(created.id)
        }
        "changeOccurrence" => {
            let item = ForecastItem::find(labels.resolve(&step["item"]))
                .await?
                .expect("the line");
            item_writer::change_occurrence(
                &item,
                date(&step["date"]),
                step["amount"].as_i64(),
                optional_date(&step["movedTo"]),
            )
            .await?;
            Value::Null
        }
        "changeFromHere" => {
            let item = ForecastItem::find(labels.resolve(&step["item"]))
                .await?
                .expect("the line");
            let day = step["day"].as_i64().map(|day| i8::try_from(day).expect("a day"));
            let frequency = (!step["frequency"].is_null()).then(|| enumerated::<ForecastFrequency>(&step["frequency"]));
            let changed =
                item_writer::change_from_here(user, item, date(&step["date"]), step["amount"].as_i64(), frequency, day)
                    .await?;
            labels.register(changed.id)
        }
        "archive" => {
            let mut item = ForecastItem::find(labels.resolve(&step["item"]))
                .await?
                .expect("the line");
            item_writer::archive(&mut item).await?;
            Value::Null
        }
        "fromCandidates" => {
            let candidates: Vec<ForecastCandidate> = step["candidates"]
                .as_array()
                .expect("candidates")
                .iter()
                .map(candidate)
                .collect();
            let made = line_writer::from_candidates(user, space_id, &candidates).await?;
            labels.register(made.id)
        }
        "manual" => {
            let month = i8::try_from(step["month"].as_i64().expect("a month")).expect("a month");
            let made = line_writer::manual(
                user,
                space_id,
                uuid(&step["account"]),
                step["name"].as_str().expect("a name"),
                step["amount"].as_i64().expect("an amount"),
                month,
                enumerated(&step["frequency"]),
            )
            .await?;
            labels.register(made.id)
        }
        "drift" => {
            let item = ForecastItem::find(labels.resolve(&step["item"]))
                .await?
                .expect("the line");
            let suggestion = drift::suggestion_for(&item).await?;
            let from = match &suggestion {
                Some(suggestion) => Some(drift::starts_on(user, &item, suggestion).await?),
                None => None,
            };
            let shown = suggestion.as_ref().map(|suggestion| {
                let mut shown = serde_json::to_value(suggestion).expect("a suggestion");
                shown["itemId"] = labels.label(suggestion.item_id);
                shown
            });
            let mut accepted = Value::Null;
            if let (Some(from), Some(suggestion)) = (from, &suggestion)
                && edit_window::allows_month(user, &calendar::month_key(from)).await?
            {
                let changed =
                    item_writer::change_from_here(user, item, from, Some(suggestion.amount), None, None).await?;
                accepted = labels.register(changed.id);
            }
            json!({ "suggestion": shown, "from": from, "accepted": accepted })
        }
        "window" => {
            let item = uuid_of_line(&step["item"], labels);
            let (month, day) = (step["month"].as_str().expect("a month"), date(&step["date"]));
            json!([
                edit_window::first_month(user),
                edit_window::last_month(user).await?,
                edit_window::allows_month(user, month).await?,
                edit_window::allows_new_date(user, day).await?,
                edit_window::allows_occurrence(user, item, day).await?,
            ])
        }
        _ => {
            start_over::start_over(user, space_id).await?;
            Value::Null
        }
    })
}

fn uuid_of_line(reference: &Value, labels: &Labels) -> Uuid {
    labels.resolve(reference)
}

/// The user's forecast tables as PHP's queries read them, with the created lines' ids named.
async fn tables(dumps: &Value, labels: &Labels) -> laravel::Result<Value> {
    let mut found = serde_json::Map::new();
    for (table, query) in dumps.as_object().expect("dumps") {
        let sql = query.as_str().expect("a query").to_owned();
        let mut text = db::default_connection()?
            .query(db::AssertSqlSafe(sql))
            .scalar::<String>()
            .await?
            .unwrap_or_else(|| "[]".to_owned());
        for (id, label) in &labels.0 {
            text = text.replace(&id.to_string(), label);
        }
        found.insert(table.clone(), serde_json::from_str(&text)?);
    }

    Ok(Value::Object(found))
}

/// The rows of each table in one order, which no query promises.
fn sorted(tables: &Value) -> Value {
    let mut tables = tables.clone();
    for rows in tables.as_object_mut().expect("tables").values_mut() {
        rows.as_array_mut().expect("rows").sort_by_key(Value::to_string);
    }

    tables
}

#[laravel::test(app = app_with_subscriptions)]
async fn forecast_writers_leave_the_rows_php_leaves(app: Application) -> laravel::Result<()> {
    let scenarios: Vec<Value> = serde_json::from_str(include_str!("fixtures/forecast-writers-by-php.json"))?;
    let (mut steps, mut mismatches) = (0, Vec::new());

    for (index, scenario) in scenarios.iter().enumerate() {
        replay(&scenario["sql"]).await?;
        let user_id = uuid(&scenario["user"]);
        let space_id = uuid(&scenario["space"]);
        let mut labels = Labels::default();

        for (number, expected) in scenario["steps"].as_array().expect("steps").iter().enumerate() {
            steps += 1;
            app.travel_to(expected["now"].as_str().expect("an instant").parse::<Timestamp>()?);
            let user = User::find(user_id).await?.expect("the user");
            let label = format!("scenario {index}, step {number} ({})", expected["op"]);
            let result = match step(&user, space_id, expected, &mut labels).await {
                Ok(result) => result,
                Err(error) => {
                    eprintln!("{label}: {error:?}");
                    json!("error")
                }
            };
            if let Some(difference) = first_difference(&label, &result, &expected["result"]) {
                mismatches.push(difference);
            }
        }

        let actual = sorted(&tables(&scenario["dumps"], &labels).await?);
        if let Some(difference) = first_difference(
            &format!("scenario {index} tables"),
            &actual,
            &sorted(&scenario["tables"]),
        ) {
            mismatches.push(difference);
        }
    }

    assert!(steps >= 500, "only {steps} steps compared");
    assert!(
        mismatches.is_empty(),
        "{} mismatches:\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );

    Ok(())
}
