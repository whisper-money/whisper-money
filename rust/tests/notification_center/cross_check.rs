//! The bell against PHP's `NotificationFeed` over random readers
//! (`fixtures/notification-feed-by-php.php`): the badge and its rows on a page, the full page, and
//! what opening a row (the reader's or a stranger's) or marking all read did to the rows and the
//! reports.

use app::models::User;
use laravel::db::{self, col};
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

use crate::support::drip_replay::restore;
use crate::support::first_difference;

/// The tables a case starts from, as the generator lists them.
const TABLES: [&str; 6] = [
    "users",
    "user_settings",
    "spaces",
    "space_user",
    "monthly_summaries",
    "notifications",
];

fn app() -> Application {
    app::testing::configure()
        .with_env("APP_NAME", "Whisper Money")
        .with_env("APP_URL", "https://app.test")
        .create()
}

/// A timestamp column as PHP's query builder hands it back.
fn column(timestamp: Option<Timestamp>) -> Value {
    timestamp.map_or(Value::Null, |timestamp| {
        json!(timestamp.strftime("%Y-%m-%d %H:%M:%S").to_string())
    })
}

async fn read_rows() -> laravel::Result<Value> {
    let rows: Vec<(String, Option<Timestamp>, Option<Timestamp>)> = db::table("notifications")
        .filter(col("read_at").is_not_null())
        .order_by(col("id"))
        .select((col("id"), col("read_at"), col("updated_at")))
        .get()
        .await?;

    Ok(rows
        .into_iter()
        .map(|(id, read_at, updated_at)| json!([id, column(read_at), column(updated_at)]))
        .collect())
}

async fn dismissed_reports() -> laravel::Result<Value> {
    let rows: Vec<(Uuid, Option<Timestamp>)> = db::table("monthly_summaries")
        .filter(col("dismissed_at").is_not_null())
        .order_by(col("id"))
        .select((col("id"), col("dismissed_at")))
        .get()
        .await?;

    Ok(rows
        .into_iter()
        .map(|(id, dismissed_at)| json!([id.to_string(), column(dismissed_at)]))
        .collect())
}

async fn notifications_prop(app: &Application, path: &str, user: &User) -> Value {
    let response = app.get(path).acting_as(user).await;
    let page = response.assert_ok().assert_inertia();

    page.page().props.get("notifications").cloned().unwrap_or(Value::Null)
}

/// What the reader's action answered: where it led, or its status.
async fn act(app: &Application, user: &User, action: &Value) -> Value {
    match action["kind"].as_str() {
        Some("open") => {
            let id = action["id"].as_str().expect("a row");
            let response = app.get(format!("/notifications/{id}")).acting_as(user).await;
            match response.header("location") {
                Some(location) if response.status().is_redirection() => json!(location),
                _ => json!(response.status().as_u16()),
            }
        }
        Some("read_all") => {
            let response = app.post("/notifications/read-all").acting_as(user).await;
            json!(response.status().as_u16())
        }
        _ => Value::Null,
    }
}

#[laravel::test(app = app)]
async fn the_bell_reads_and_marks_rows_as_php_does(app: Application) -> laravel::Result<()> {
    let cases: Vec<Value> = serde_json::from_str(include_str!("../fixtures/notification-feed-by-php.json"))?;
    let mut mismatches = Vec::new();

    for (index, case) in cases.iter().enumerate() {
        app.travel_to(case["now"].as_str().expect("an instant").parse::<Timestamp>()?);
        restore(&TABLES, &case["sql"]).await?;
        let user = User::find_or_fail(case["user"].as_str().expect("a reader").parse::<Uuid>()?).await?;

        let bell = notifications_prop(&app, "/settings/appearance", &user).await;
        let page = notifications_prop(&app, "/notifications", &user).await;
        let result = act(&app, &user, &case["action"]).await;
        let rust = json!({
            "bell": bell,
            "page": page,
            "result": result,
            "read": read_rows().await?,
            "dismissed": dismissed_reports().await?,
        });
        let php = json!({
            "bell": case["bell"],
            "page": case["page"],
            "result": case["action"]["result"],
            "read": case["read"],
            "dismissed": case["dismissed"],
        });

        if let Some(difference) = first_difference("", &rust, &php) {
            mismatches.push(format!("case {index} ({}): {difference}", case["language"]));
        }
    }

    assert!(
        mismatches.is_empty(),
        "{} of {} cases differ:\n{}",
        mismatches.len(),
        cases.len(),
        mismatches.iter().take(8).cloned().collect::<Vec<_>>().join("\n")
    );

    Ok(())
}
