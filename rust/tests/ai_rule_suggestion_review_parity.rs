//! The review of the AI's rule suggestions against PHP: the requests
//! `fixtures/ai-rule-suggestion-review.json` made of random users (show, preview, accept, and
//! generate where it reaches no model), made again here from the same rows, comparing each response
//! and what it left in the user's rows. No provider is reached.

use std::collections::HashMap;

use crate::support::{first_difference, replay, whole_floats_as_integers};
use app::models::User;
use laravel::db::{self, col};
use laravel::numeric::Decimal;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

const FIXTURE: &str = include_str!("fixtures/ai-rule-suggestion-review.json");

const SETTINGS: [(&str, &str); 4] = [
    ("eligibility_min_transactions", "AI_SUGGESTIONS_MIN_TRANSACTIONS"),
    ("min_match_count", "AI_SUGGESTIONS_MIN_MATCH_COUNT"),
    ("throttle_days", "AI_SUGGESTIONS_THROTTLE_DAYS"),
    ("auto_select_confidence", "AI_SUGGESTIONS_AUTO_SELECT"),
];

/// The app with the configuration of the fixture's group `index`.
fn configured(index: usize) -> Application {
    let fixture: Value = serde_json::from_str(FIXTURE).expect("the fixture");
    let group = &fixture["groups"][index];
    let subscriptions = if group["subscriptions"].as_bool().unwrap_or_default() {
        "true"
    } else {
        "false"
    };
    let mut config = app::testing::configure().with_env("SUBSCRIPTIONS_ENABLED", subscriptions);
    for (key, env) in SETTINGS {
        let value: &'static str = Box::leak(group[key].to_string().into_boxed_str());
        config = config.with_env(env, value);
    }

    config.create()
}

fn defaults() -> Application {
    configured(0)
}

fn low_bars_and_a_short_throttle() -> Application {
    configured(1)
}

fn no_bars_and_no_throttle() -> Application {
    configured(2)
}

fn with_subscriptions() -> Application {
    configured(3)
}

#[derive(db::FromRow)]
struct RuleRow {
    id: Uuid,
    title: String,
    priority: i32,
    origin: String,
    rules_json: Value,
    action_category_id: Option<Uuid>,
    deleted_at: Option<Timestamp>,
}

#[derive(db::FromRow)]
struct CategoryRow {
    id: Uuid,
    name: String,
    r#type: String,
    cashflow_direction: String,
    parent_id: Option<Uuid>,
    deleted_at: Option<Timestamp>,
}

#[derive(db::FromRow)]
struct TransactionRow {
    id: Uuid,
    category_id: Option<Uuid>,
    category_source: Option<String>,
    categorized_by_rule_id: Option<Uuid>,
    ai_confidence: Option<Decimal>,
}

#[derive(db::FromRow)]
struct StatusRow {
    id: Uuid,
    status: String,
}

/// What a step left in the user's rows, as the fixture's `$effects` records it: the rows it made
/// named by their name, those it was given by their id.
async fn effects(user_id: Uuid, known: &[String]) -> laravel::Result<Value> {
    let categories: Vec<CategoryRow> = db::table("categories")
        .select(["id", "name", "type", "cashflow_direction", "parent_id", "deleted_at"])
        .filter(col("user_id").eq(user_id))
        .get()
        .await?;
    let rules: Vec<RuleRow> = db::table("automation_rules")
        .select([
            "id",
            "title",
            "priority",
            "origin",
            "rules_json",
            "action_category_id",
            "deleted_at",
        ])
        .filter(col("user_id").eq(user_id))
        .get()
        .await?;
    let category_names: HashMap<Uuid, &str> = categories.iter().map(|row| (row.id, row.name.as_str())).collect();
    let rule_titles: HashMap<Uuid, &str> = rules.iter().map(|row| (row.id, row.title.as_str())).collect();
    let is_known = |id: Uuid| known.contains(&id.to_string());
    let category = |id: Option<Uuid>| {
        id.map(|id| match category_names.get(&id) {
            _ if is_known(id) => id.to_string(),
            Some(name) => format!("new:{name}"),
            None => format!("new:{id}"),
        })
    };
    let rule = |id: Option<Uuid>| {
        id.map(|id| match rule_titles.get(&id) {
            _ if is_known(id) => id.to_string(),
            Some(title) => format!("rule:{title}"),
            None => format!("rule:{id}"),
        })
    };

    let mut rule_rows: Vec<(String, Value)> = rules
        .iter()
        .map(|row| {
            let id = rule(Some(row.id)).unwrap_or_default();
            let key = format!("{:08}|{id}", row.priority + 1000);
            (
                key,
                json!({
                    "id": id,
                    "title": row.title,
                    "priority": row.priority,
                    "origin": row.origin,
                    "rules_json": row.rules_json,
                    "action_category_id": category(row.action_category_id),
                    "deleted": row.deleted_at.is_some(),
                }),
            )
        })
        .collect();
    rule_rows.sort_by(|(a, _), (b, _)| a.cmp(b));
    let mut category_rows: Vec<Value> = categories
        .iter()
        .map(|row| {
            json!({
                "id": category(Some(row.id)),
                "name": row.name,
                "type": row.r#type,
                "cashflow_direction": row.cashflow_direction,
                "parent_id": category(row.parent_id),
                "deleted": row.deleted_at.is_some(),
            })
        })
        .collect();
    category_rows.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));

    let mut transactions: Vec<TransactionRow> = db::table("transactions")
        .select([
            "id",
            "category_id",
            "category_source",
            "categorized_by_rule_id",
            "ai_confidence",
        ])
        .filter(col("user_id").eq(user_id))
        .get()
        .await?;
    transactions.sort_by_key(|row| row.id.to_string());
    let run_rows: Vec<StatusRow> = db::table("suggestion_runs")
        .select(["id", "status"])
        .filter(col("user_id").eq(user_id))
        .get()
        .await?;
    let run_ids: Vec<Uuid> = run_rows.iter().map(|row| row.id).collect();
    let mut suggestions: Vec<StatusRow> = db::table("rule_suggestions")
        .select(["id", "status"])
        .filter(col("suggestion_run_id").is_in(run_ids))
        .get()
        .await?;
    suggestions.sort_by_key(|row| row.id.to_string());
    let mut runs: Vec<String> = run_rows
        .iter()
        .map(|row| {
            if is_known(row.id) {
                format!("{}:{}", row.id, row.status)
            } else {
                format!("new:{}", row.status)
            }
        })
        .collect();
    runs.sort();

    Ok(json!({
        "rules": rule_rows.into_iter().map(|(_, row)| row).collect::<Vec<_>>(),
        "categories": category_rows,
        "transactions": transactions.iter().map(|row| json!({
            "id": row.id,
            "category_id": category(row.category_id),
            "category_source": row.category_source,
            "categorized_by_rule_id": rule(row.categorized_by_rule_id),
            "ai_confidence": row.ai_confidence.as_ref().map(ToString::to_string),
        })).collect::<Vec<_>>(),
        "suggestions": suggestions.iter().map(|row| json!({ "id": row.id, "status": row.status })).collect::<Vec<_>>(),
        "runs": runs,
    }))
}

fn compared(label: &str, mut rust: Value, mut recorded: Value, mismatches: &mut Vec<String>) {
    whole_floats_as_integers(&mut rust);
    whole_floats_as_integers(&mut recorded);
    if let Some(difference) = first_difference(label, &rust, &recorded) {
        mismatches.push(difference);
    }
}

#[derive(Default)]
struct Tally {
    users: usize,
    requests: HashMap<String, usize>,
    accepted: usize,
    rules_created: u64,
    transactions_categorized: u64,
    cards: usize,
    mismatches: Vec<String>,
}

async fn replay_group(app: &Application, index: usize) -> laravel::Result<Tally> {
    let fixture: Value = serde_json::from_str(FIXTURE)?;
    let group = &fixture["groups"][index];
    app.travel_to("2026-12-01T10:00:00Z".parse::<Timestamp>()?);
    let mut tally = Tally::default();

    for (number, scenario) in group["scenarios"].as_array().expect("scenarios").iter().enumerate() {
        replay(&scenario["sql"]).await?;
        tally.users += 1;
        let user_id: Uuid = scenario["user"].as_str().expect("a user").parse()?;
        let user = User::query()
            .filter(User::id.eq(user_id))
            .first()
            .await?
            .expect("the user");
        let known: Vec<String> = serde_json::from_value(scenario["known"].clone())?;

        for (step_number, step) in scenario["steps"].as_array().expect("steps").iter().enumerate() {
            let op = step["op"].as_str().expect("an op");
            *tally.requests.entry(op.to_owned()).or_default() += 1;
            let label = format!("group {index}, scenario {number}, step {step_number} ({op})");
            let response = match op {
                "show" => {
                    app.get("/ai/rule-suggestions")
                        .acting_as(&user)
                        .header("Accept", "application/json")
                        .await
                }
                "generate" => {
                    app.post("/ai/rule-suggestions/generate")
                        .acting_as(&user)
                        .header("Accept", "application/json")
                        .await
                }
                _ => {
                    app.post(format!("/ai/rule-suggestions/{op}"))
                        .acting_as(&user)
                        .header("Accept", "application/json")
                        .json(step["body"].clone())
                        .await
                }
            };
            let recorded = &step["response"];
            if op == "show" && recorded["status"] == 200 {
                tally.cards += recorded["json"]["suggestions"].as_array().map_or(0, Vec::len);
            }
            if op == "accept" && recorded["status"] == 200 {
                tally.accepted += 1;
                tally.rules_created += recorded["json"]["summary"]["rules_created"]
                    .as_u64()
                    .unwrap_or_default();
                tally.transactions_categorized += recorded["json"]["summary"]["transactions_categorized"]
                    .as_u64()
                    .unwrap_or_default();
            }
            compared(
                &label,
                json!({ "status": response.status().as_u16(), "json": response.json() }),
                recorded.clone(),
                &mut tally.mismatches,
            );
            if step.get("effects").is_some() {
                compared(
                    &format!("{label} effects"),
                    effects(user_id, &known).await?,
                    step["effects"].clone(),
                    &mut tally.mismatches,
                );
            }
        }
    }

    Ok(tally)
}

fn assert_matches(tally: &Tally) {
    assert!(tally.users >= 20, "only {} users compared", tally.users);
    assert!(
        tally.mismatches.is_empty(),
        "{} mismatches over {} users, requests {:?}:\n{}",
        tally.mismatches.len(),
        tally.users,
        tally.requests,
        tally.mismatches.join("\n")
    );
    eprintln!(
        "{} users, requests {:?}, {} accepted ({} rules, {} transactions categorized), {} cards: 0 mismatches",
        tally.users, tally.requests, tally.accepted, tally.rules_created, tally.transactions_categorized, tally.cards
    );
}

#[laravel::test(app = defaults)]
async fn the_default_settings_review_as_recorded(app: Application) -> laravel::Result<()> {
    assert_matches(&replay_group(&app, 0).await?);

    Ok(())
}

#[laravel::test(app = low_bars_and_a_short_throttle)]
async fn low_bars_and_a_short_throttle_review_as_recorded(app: Application) -> laravel::Result<()> {
    assert_matches(&replay_group(&app, 1).await?);

    Ok(())
}

#[laravel::test(app = no_bars_and_no_throttle)]
async fn no_bars_and_no_throttle_review_as_recorded(app: Application) -> laravel::Result<()> {
    assert_matches(&replay_group(&app, 2).await?);

    Ok(())
}

/// With subscriptions on: who is told suggestions need a paid plan, by plan and linked bank.
#[laravel::test(app = with_subscriptions)]
async fn with_subscriptions_review_as_recorded(app: Application) -> laravel::Result<()> {
    assert_matches(&replay_group(&app, 3).await?);

    Ok(())
}
