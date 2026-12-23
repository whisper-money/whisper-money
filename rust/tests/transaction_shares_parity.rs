//! A transaction's own share against PHP: the reads and writes `fixtures/transaction-shares-by-php.php`
//! made as random users, made again over the same rows. Each answer, and after a write every row's
//! share, every budget snapshot and every period's alerts, must be the same.

use laravel::cache;
use laravel::db;
use laravel::http::client as http;
use laravel::queue;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

use crate::support::{first_difference, replay, whole_floats_as_integers};
use app::models::User;

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().expect(key)
}

/// What `line` reads from every row of `from`, in one order.
async fn lines(line: &str, from: &str) -> laravel::Result<Value> {
    let sql = format!("select cast(coalesce(json_arrayagg(concat_ws('|', {line})), json_array()) as char) from {from}");
    let text = db::default_connection()?
        .query(db::AssertSqlSafe(sql))
        .scalar::<String>()
        .await?
        .unwrap_or_default();

    Ok(sorted(&serde_json::from_str(&text)?))
}

fn sorted(lines: &Value) -> Value {
    let mut lines = lines.as_array().expect("lines").clone();
    lines.sort_by_key(Value::to_string);

    lines.into()
}

/// What a write left behind, whichever ids the parts of a split got.
async fn state(user: &User) -> laravel::Result<Value> {
    let user = user.id;
    let periods =
        format!("(select id from budget_periods where budget_id in (select id from budgets where user_id = '{user}'))");

    Ok(json!({
        "shares": lines(
            "coalesce(split_parent_id, id), amount, coalesce(ownership_percentage, '-')",
            &format!("transactions where user_id = '{user}' and deleted_at is null"),
        ).await?,
        "budgets": lines(
            "budget_period_id, transaction_id, amount",
            &format!("budget_transactions where budget_period_id in {periods}"),
        ).await?,
        "alerts": lines(
            "id, close_to_limit_notified, over_limit_notified",
            &format!("budget_periods where id in {periods}"),
        ).await?,
    }))
}

async fn send(app: &Application, user: &User, token: &str, step: &Value) -> laravel::Result<(u16, Value)> {
    let uri = text(step, "uri");
    let body = step["body"].as_str().unwrap_or_default().to_owned();
    if uri.starts_with("/transactions?") || uri == "/transactions" {
        let response = app.get(uri).acting_as(user).await;
        let status = response.status().as_u16();
        let mut answer = serde_json::Map::new();
        let page = response.assert_inertia();
        page.satisfies("transactions.data", |rows: Vec<Value>| {
            let shares = rows.iter().map(|row| {
                json!([
                    row["id"],
                    row["ownership_percentage"],
                    row["effective_ownership_percentage"]
                ])
            });
            answer.insert("shares".to_owned(), shares.collect());
            true
        });
        let reloaded = page.reload_only(&["dayTotals", "filterSummary"]).await;
        for prop in ["dayTotals", "filterSummary"] {
            reloaded.satisfies(prop, |value: Value| {
                answer.insert(prop.to_owned(), value);
                true
            });
        }

        return Ok((status, answer.into()));
    }

    let request = match text(step, "method") {
        "GET" => app.get(uri),
        "PATCH" => app.patch(uri).body(body),
        "POST" => app.post(uri).body(body),
        other => panic!("{other}"),
    };
    let request = if uri.starts_with("/api/v1") {
        request.header("authorization", format!("Bearer {token}"))
    } else {
        request.acting_as(user)
    };
    let response = request
        .header("content-type", "application/json")
        .header("accept", "application/json")
        .await;

    Ok((response.status().as_u16(), response.json()))
}

/// The parts of a split got ids and timestamps of their own on each side.
fn settled(step: &Value, mut answer: Value) -> Value {
    whole_floats_as_integers(&mut answer);
    if text(step, "uri").ends_with("/split") {
        for part in answer["data"].as_array_mut().into_iter().flatten() {
            part.as_object_mut().expect("a part").remove("id");
        }
    }

    answer
}

#[laravel::test]
async fn transaction_shares_weigh_every_figure_as_php_does(app: Application) -> laravel::Result<()> {
    // No rate is ever fetched: PHP had none but those stored either.
    let _rates = http::fake().with("*", http::response().status(404));
    let _queue = queue::fake();
    let worlds: Vec<Value> = serde_json::from_str(include_str!("fixtures/transaction-shares-by-php.json"))?;
    let mut mismatches = Vec::new();
    let mut compared = 0;

    for (index, world) in worlds.iter().enumerate() {
        app.travel_to(text(world, "at").parse::<Timestamp>()?);
        replay(&world["sql"]).await?;
        let user = User::find_or_fail(text(world, "user").parse::<laravel::str::Uuid>()?).await?;

        for (number, step) in world["steps"].as_array().expect("steps").iter().enumerate() {
            cache::flush().await?;
            let (status, answer) = send(&app, &user, text(world, "token"), step).await?;
            compared += 1;

            let mut rust = json!({ "status": status, "answer": settled(step, answer), "state": null });
            if !step["state"].is_null() {
                rust["state"] = state(&user).await?;
            }
            let mut left = step["state"].clone();
            for lines in left.as_object_mut().into_iter().flatten() {
                *lines.1 = sorted(lines.1);
            }
            let php = json!({
                "status": step["status"], "answer": settled(step, step["answer"].clone()), "state": left,
            });
            if let Some(difference) = first_difference("", &rust, &php) {
                mismatches.push(format!(
                    "#{index}.{number} {} {} {}: {}",
                    text(step, "method"),
                    text(step, "uri"),
                    step["body"].as_str().unwrap_or_default(),
                    difference.chars().take(400).collect::<String>()
                ));
            }
        }
    }

    assert_eq!(compared, 300);
    assert!(
        mismatches.is_empty(),
        "{} mismatches:\n{}",
        mismatches.len(),
        mismatches.iter().take(40).cloned().collect::<Vec<_>>().join("\n")
    );

    Ok(())
}
