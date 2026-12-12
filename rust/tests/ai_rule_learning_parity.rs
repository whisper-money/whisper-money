//! The rule learning against PHP: the steps `fixtures/ai-rule-learning-by-php.php` took on random
//! users (the AI labelling a transaction and the learner learning from it, the user's rules
//! categorizing one, corrections through the update and bulk routes), taken again here from the
//! same rows, each step's result and the user's rules, transactions and category corrections after
//! it compared.

use app::models::{AutomationRule, Transaction, User};
use app::services::ai::categorization::CategorizationOutcome;
use app::services::ai::rule_learner::RuleLearner;
use app::services::automation_rules::AutomationRuleService;
use laravel::db;
use laravel::queue;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use serde_json::{Value, json};
use support::{first_difference, replay};

mod support;

fn uuid(value: &Value) -> Uuid {
    value.as_str().expect("an id").parse().expect("a uuid")
}

/// Writes what PHP's categorizer recorded on the transaction.
async fn record(id: Uuid, changes: &Value) -> laravel::Result<()> {
    let sets: Vec<String> = changes
        .as_object()
        .expect("changes")
        .iter()
        .map(|(column, value)| match value {
            Value::Null => format!("`{column}` = NULL"),
            Value::String(text) => format!("`{column}` = '{}'", text.replace('\'', "''")),
            other => format!("`{column}` = '{other}'"),
        })
        .collect();
    let sql = format!("UPDATE transactions SET {} WHERE id = '{id}'", sets.join(", "));
    db::default_connection()?
        .query(db::AssertSqlSafe(sql))
        .unprepared()
        .await?;

    Ok(())
}

/// A rule as a step reports it: by priority, which is unique per user, as ids differ.
fn rule_shape(rule: Option<&AutomationRule>) -> Value {
    rule.map_or(
        Value::Null,
        |rule| json!({ "priority": rule.priority, "title": rule.title, "category": rule.action_category_id }),
    )
}

/// The user's rows, read with the query PHP read them with, in the same order; the transactions
/// only those given, every one when none is.
async fn snapshot(sql: &str, user_id: Uuid, ids: Option<&[Value]>) -> laravel::Result<Value> {
    let sql = sql.replace('?', &format!("'{user_id}'"));
    let text: String = db::default_connection()?
        .query(db::AssertSqlSafe(sql))
        .scalar()
        .await?
        .expect("a snapshot");
    let mut state: Value = serde_json::from_str(&text)?;
    whole_floats_as_integers(&mut state);
    for table in ["rules", "transactions", "corrections"] {
        if state[table].is_null() {
            state[table] = json!([]);
        }
    }
    let rows = |table: &str, state: &mut Value| state[table].as_array_mut().expect("rows").clone();
    let mut rules = rows("rules", &mut state);
    rules.sort_by_key(|rule| rule["priority"].as_i64());
    let mut transactions = rows("transactions", &mut state);
    if let Some(ids) = ids {
        transactions.retain(|row| ids.contains(&row["id"]));
    }
    transactions.sort_by_key(|row| row["id"].as_str().unwrap_or_default().to_owned());
    let mut corrections = rows("corrections", &mut state);
    corrections.sort_by_key(php_order);

    Ok(json!({ "rules": rules, "transactions": transactions, "corrections": corrections }))
}

/// `json_encode` writes a float without a fraction as an integer: `1.000` is `1`.
fn whole_floats_as_integers(value: &mut Value) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(whole_floats_as_integers),
        Value::Object(fields) => fields.values_mut().for_each(whole_floats_as_integers),
        Value::Number(number) if number.is_f64() => {
            let float = number.as_f64().unwrap_or_default();
            if float.fract() == 0.0 {
                #[allow(clippy::cast_possible_truncation, reason = "a confidence, at most 1")]
                let whole = float as i64;
                *value = json!(whole);
            }
        }
        _ => {}
    }
}

/// A correction as PHP's `json_encode` writes it, which PHP sorts the rows by: its keys in the
/// order MySQL's JSON keeps them, shortest first.
fn php_order(row: &Value) -> String {
    let mut keys: Vec<(&String, &Value)> = row.as_object().expect("a row").iter().collect();
    keys.sort_by(|(left, _), (right, _)| left.len().cmp(&right.len()).then_with(|| left.cmp(right)));
    let pairs: Vec<String> = keys
        .iter()
        .map(|(key, value)| format!("{}:{value}", json!(key)))
        .collect();
    format!("{{{}}}", pairs.join(","))
}

async fn learned(user_id: Uuid, rule_id: Option<&Value>) -> laravel::Result<Value> {
    let Some(rule_id) = rule_id.filter(|id| !id.is_null()) else {
        return Ok(Value::Null);
    };
    let rule = AutomationRule::query()
        .filter(AutomationRule::id.eq(uuid(rule_id)) & AutomationRule::user_id.eq(user_id))
        .first()
        .await?;

    Ok(rule_shape(rule.as_ref()))
}

#[laravel::test]
async fn rules_learned_are_the_ones_php_learns(app: Application) -> laravel::Result<()> {
    let fixture: Value = serde_json::from_str(include_str!("fixtures/ai-rule-learning-by-php.json"))?;
    let sql = fixture["snapshot_sql"].as_str().expect("the snapshot query");
    let _queue = queue::fake();
    let (mut steps, mut mismatches) = (0, Vec::new());

    for (index, scenario) in fixture["scenarios"].as_array().expect("scenarios").iter().enumerate() {
        replay(&scenario["sql"]).await?;
        let user_id = uuid(&scenario["user"]);
        let user = User::find(user_id).await?.expect("the user");

        for (number, step) in scenario["steps"].as_array().expect("steps").iter().enumerate() {
            steps += 1;
            let label = format!("scenario {index}, step {number} ({})", step["op"]);
            let result = match step["op"].as_str().expect("an op") {
                "ai" => {
                    let id = uuid(&step["id"]);
                    record(id, &step["changes"]).await?;
                    let outcome = &step["outcome"];
                    let mut outcome = CategorizationOutcome {
                        transaction: Transaction::find(id).await?.expect("the transaction"),
                        category_id: uuid(&outcome["category"]),
                        confidence: outcome["confidence"].as_f64().expect("a confidence"),
                        merchant_unambiguous: outcome["merchant_unambiguous"].as_bool().expect("a flag"),
                        applied: outcome["applied"].as_bool().expect("a flag"),
                    };
                    rule_shape(RuleLearner::default().learn(&mut outcome).await?.as_ref())
                }
                "rules" => {
                    let mut transaction = Transaction::find(uuid(&step["id"])).await?.expect("the transaction");
                    json!(
                        AutomationRuleService::default()
                            .apply_rules(&mut transaction, true)
                            .await?
                    )
                }
                "update" => {
                    let response = app
                        .patch(format!("/transactions/{}", uuid(&step["id"])))
                        .acting_as(&user)
                        .json(&step["body"])
                        .await;
                    let body = response.json();
                    json!({
                        "status": response.status().as_u16(),
                        "learned_rule": learned(user_id, body["learned_rule"].get("id")).await?,
                    })
                }
                _ => {
                    let response = app
                        .patch("/transactions/bulk")
                        .acting_as(&user)
                        .json(&step["body"])
                        .await;
                    json!({ "status": response.status().as_u16(), "count": response.json()["count"] })
                }
            };
            if let Some(difference) = first_difference(&label, &result, &step["result"]) {
                mismatches.push(difference);
            }

            let touched: Vec<Value> = step["body"]["transaction_ids"]
                .as_array()
                .cloned()
                .unwrap_or_else(|| vec![step["id"].clone()]);
            let state = snapshot(sql, user_id, Some(&touched)).await?;
            if let Some(difference) = first_difference(&format!("{label} state"), &state, &step["state"]) {
                mismatches.push(difference);
            }
        }

        let state = snapshot(sql, user_id, None).await?;
        if let Some(difference) = first_difference(&format!("scenario {index} end"), &state, &scenario["state"]) {
            mismatches.push(difference);
        }
    }

    assert!(steps >= 1000, "only {steps} steps compared");
    assert!(
        mismatches.is_empty(),
        "{} mismatches in {steps} steps:\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );

    Ok(())
}
