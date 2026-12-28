//! The forms behind the transactions page, the balances dialog and the importer: the payloads
//! `fixtures/ledger-forms.json` sent as random users, sent again over the same rows. Each answer,
//! every error of every field included, and the rows it leaves must be the same.

use app::models::User;
use laravel::cache;
use laravel::db;
use laravel::http::client as http;
use laravel::queue;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

use crate::support::{first_difference, replay, whole_floats_as_integers};

pub fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().expect(key)
}

/// What `line` reads from every row of `from`, in one order.
pub async fn lines(line: &str, from: &str) -> laravel::Result<Value> {
    let sql = format!("select cast(coalesce(json_arrayagg(concat_ws('|', {line})), json_array()) as char) from {from}");
    let text = db::default_connection()?
        .query(db::AssertSqlSafe(sql))
        .scalar::<String>()
        .await?
        .unwrap_or_default();
    let mut lines: Vec<String> = serde_json::from_str(&text)?;
    lines.sort_unstable();

    Ok(json!(lines))
}

/// Every row of the user's, but for the ids each side makes up.
async fn state(user: Uuid) -> laravel::Result<Value> {
    Ok(json!({
        "transactions": lines(
            "lower(account_id), lower(coalesce(category_id, '-')), coalesce(category_source, '-'), description, coalesce(source_description, '-'), transaction_date, coalesce(source_date, '-'), amount, coalesce(ownership_percentage, '-'), currency_code, coalesce(notes, '-'), coalesce(creditor_name, '-'), coalesce(debtor_name, '-'), source, coalesce(external_transaction_id, '-'), coalesce(space_id, '-'), updated_at, coalesce((select group_concat(labels.name order by labels.name) from label_transaction join labels on labels.id = label_id where transaction_id = transactions.id), '-')",
            &format!("transactions where user_id = '{user}'"),
        ).await?,
        "balances": lines(
            "account_id, balance_date, balance, coalesce(invested_amount, '-'), derived, updated_at",
            &format!("account_balances where account_id in (select id from accounts where user_id = '{user}')"),
        ).await?,
    }))
}

/// Without the id each side makes up, the order MySQL hands labels back in, and the owner and
/// account the recording happens to have loaded, which no client reads. The recording keeps an id
/// in the case it was sent in, which every comparison ignores.
fn settled(mut answer: Value) -> Value {
    whole_floats_as_integers(&mut answer);
    if let Some(row) = answer.get_mut("data").and_then(Value::as_object_mut) {
        for key in ["id", "user", "account"] {
            row.remove(key);
        }
        for key in ["account_id", "category_id"] {
            if let Some(id) = row.get(key).and_then(Value::as_str).map(str::to_lowercase) {
                row.insert(key.to_owned(), json!(id));
            }
        }
        if let Some(labels) = row.get("labels").and_then(Value::as_array) {
            let mut names: Vec<String> = labels.iter().map(|label| text(label, "id").to_owned()).collect();
            names.sort_unstable();
            row.insert("labels".to_owned(), json!(names));
        }
    }

    answer
}

#[laravel::test]
async fn the_ledger_forms_take_and_refuse_what_was_recorded(app: Application) -> laravel::Result<()> {
    let _rates = http::fake().with("*", http::response().status(404));
    let _queue = queue::fake();
    let worlds: Vec<Value> = serde_json::from_str(include_str!("fixtures/ledger-forms.json"))?;
    let mut mismatches = Vec::new();
    let mut compared = 0;

    for (index, world) in worlds.iter().enumerate() {
        replay(&world["sql"]).await?;
        let user_id = text(world, "user").parse::<Uuid>()?;
        let user = User::find_or_fail(user_id).await?;

        for (number, step) in world["steps"].as_array().expect("steps").iter().enumerate() {
            app.travel_to(text(step, "at").parse::<Timestamp>()?);
            cache::flush().await?;
            let request = match text(step, "method") {
                "PATCH" => app.patch(text(step, "uri")),
                _ => app.post(text(step, "uri")),
            };
            let response = request
                .body(text(step, "body").to_owned())
                .acting_as(&user)
                .header("content-type", "application/json")
                .header("accept", "application/json")
                .await;
            let status = response.status().as_u16();
            compared += 1;

            let mut rust = json!({ "status": status, "answer": null, "state": null });
            if status < 500 && status != 404 {
                rust["answer"] = settled(response.json());
            }
            if !step["state"].is_null() {
                rust["state"] = state(user_id).await?;
            }
            let recorded =
                json!({ "status": step["status"], "answer": settled(step["answer"].clone()), "state": step["state"] });
            if let Some(difference) = first_difference("", &rust, &recorded) {
                mismatches.push(format!(
                    "#{index}.{number} {} {} {}: {}",
                    text(step, "method"),
                    text(step, "uri"),
                    text(step, "body"),
                    difference.chars().take(700).collect::<String>()
                ));
            }
        }
    }

    assert_eq!(compared, 900);
    assert!(
        mismatches.is_empty(),
        "{} mismatches:\n{}",
        mismatches.len(),
        mismatches.iter().take(60).cloned().collect::<Vec<_>>().join("\n")
    );

    Ok(())
}
