//! `App\Services\Notifications\NotificationFeed`: what the bell shows, and what reading a row
//! does.
//!
//! Every notification type lands in the same `notifications` table, so this is the one place
//! that turns a stored row into a line the reader can act on: a kind for the glyph, a title, a
//! body, and where it leads. Anything that depends on the reader's language today is built here,
//! at read time, in the language of the request.

use laravel::db::{self, col};
use laravel::str::Uuid;
use laravel::time::Timestamp;
use laravel::time::civil::Date;
use serde_json::{Value, json};

use crate::http::handlers::is_empty_value;
use crate::http::middleware::current_language;
use crate::locale::Translations;
use crate::models::{MonthlySummary, User, model_date};
use crate::notifications::{
    AchievementUnlocked, AchievementsWelcome, ForecastAlertRaised, MonthlySavingsGoalClosed, MonthlySummaryReady,
    NOTIFIABLE_USER, rows_of,
};
use crate::parity::PortOf;
use crate::services::achievements::{catalog, progress};
use crate::services::monthly_summary::as_float;
use crate::support::dates::{month_name, now_seconds};

/// Rows the bell shows before pointing at the full page.
const RECENT: u64 = 6;
/// The page shows this many rows in one go: no pagination until somebody scrolls past them.
const PAGE: u64 = 50;

/// What a goal's figure is counted in when its row doesn't say.
const DEFAULT_GOAL_CURRENCY: &str = "USD";

/// A stored row of the bell.
struct Row {
    id: String,
    r#type: String,
    data: Value,
    read_at: Option<Timestamp>,
    created_at: Option<Timestamp>,
}

type Columns = (String, String, String, Option<Timestamp>, Option<Timestamp>);

/// A row with the reader's unread count riding along.
type BellColumns = (String, String, String, Option<Timestamp>, Option<Timestamp>, i64);

impl From<Columns> for Row {
    fn from((id, r#type, data, read_at, created_at): Columns) -> Self {
        Self {
            id,
            r#type,
            data: serde_json::from_str(&data).unwrap_or(Value::Null),
            read_at,
            created_at,
        }
    }
}

/// The reader's rows, newest first.
fn latest_of(user_id: Uuid) -> db::Builder {
    rows_of(user_id).order_by(col("created_at").desc())
}

const COLUMNS: [&str; 5] = ["id", "type", "data", "read_at", "created_at"];

async fn fetch(query: db::Builder) -> laravel::Result<Vec<Row>> {
    let rows: Vec<Columns> = query.select(COLUMNS.map(col)).get().await?;

    Ok(rows.into_iter().map(Row::from).collect())
}

/// The badge and the latest rows, shared with every page (`forBell`). One query, not two: this
/// runs on every render of every screen, so the unread count rides along as a column on the rows.
/// With no rows there is nothing unread either.
///
/// # Errors
///
/// Fails when the notifications can't be read.
pub async fn for_bell(user: &User) -> laravel::Result<Value> {
    let user_id = user.id.to_string();
    let unread_total = db::raw!(
        "(select count(*) from `notifications` as `unread` where `unread`.`notifiable_type` = {NOTIFIABLE_USER} \
         and `unread`.`notifiable_id` = {user_id} and `unread`.`read_at` is null) as `unread_total`"
    );
    let rows: Vec<BellColumns> = latest_of(user.id)
        .select((
            col("id"),
            col("type"),
            col("data"),
            col("read_at"),
            col("created_at"),
            unread_total,
        ))
        .limit(RECENT)
        .get()
        .await?;
    let unread = rows.first().map_or(0, |row| row.5);
    let rows: Vec<Row> = rows
        .into_iter()
        .map(|(id, r#type, data, read_at, created_at, _)| Row::from((id, r#type, data, read_at, created_at)))
        .collect();

    Ok(json!({ "unread": unread, "recent": present(&rows) }))
}

/// The full page's rows (`page`).
///
/// # Errors
///
/// Fails when the notifications can't be read.
pub async fn page(user: &User) -> laravel::Result<Vec<Value>> {
    Ok(present(&fetch(latest_of(user.id).limit(PAGE)).await?))
}

/// Marks one of the reader's rows read and hands back where it points, the full list when it
/// points nowhere (`open`, with the controller's fallback). Reading the row that announced a
/// summary also puts the dashboard notice for it away, so the two never nag about the same month.
///
/// # Errors
///
/// A 404 when the row isn't the reader's, so another reader's row is never even loaded; fails
/// when the notifications or the summaries can't be read or written.
pub async fn open(user: &User, id: &str) -> laravel::Result<String> {
    let row = fetch(rows_of(user.id).filter(col("id").eq(id)).limit(1))
        .await?
        .pop()
        .ok_or_else(|| laravel::abort(404))?;

    if row.read_at.is_none() {
        let now = now_seconds()?;
        db::table("notifications")
            .filter(col("id").eq(id))
            .update(db::Values::new().set("read_at", now).set("updated_at", now))
            .await?;
    }
    dismiss_notices_for(std::slice::from_ref(&row)).await?;

    Ok(url_of(&row).unwrap_or_else(|| laravel::url::to("/notifications")))
}

/// Marks every row read (`markAllRead`), putting away the notices of the summaries among them.
///
/// # Errors
///
/// Fails when the notifications or the summaries can't be read or written.
pub async fn mark_all_read(user: &User) -> laravel::Result<()> {
    let unread = fetch(rows_of(user.id).filter(col("read_at").is_null())).await?;
    let now = now_seconds()?;
    rows_of(user.id)
        .filter(col("read_at").is_null())
        .update(db::Values::new().set("read_at", now).set("updated_at", now))
        .await?;

    dismiss_notices_for(&unread).await
}

/// Reads the bell's row for the report, wherever it was opened or put away
/// (`NotificationFeed::markReadForSummary`).
///
/// # Errors
///
/// Fails when the notifications can't be written.
pub async fn mark_read_for_summary(summary: &MonthlySummary) -> laravel::Result<()> {
    let now = now_seconds()?;

    MonthlySummaryReady::rows_about(summary.user_id, summary)
        .filter(col("read_at").is_null())
        .update(db::Values::new().set("read_at", now).set("updated_at", now))
        .await?;

    Ok(())
}

/// Puts away the dashboard notices of the summaries `rows` announced, through the model so
/// dismissing here and from the notice stay one rule.
async fn dismiss_notices_for(rows: &[Row]) -> laravel::Result<()> {
    let summary_ids: Vec<Uuid> = rows
        .iter()
        .filter(|row| row.r#type == MonthlySummaryReady::STORED_CLASS)
        .filter_map(|row| row.data["summary_id"].as_str()?.parse().ok())
        .collect();
    if summary_ids.is_empty() {
        return Ok(());
    }

    let summaries = MonthlySummary::query()
        .filter(MonthlySummary::id.is_in(summary_ids) & MonthlySummary::dismissed_at.is_null())
        .get()
        .await?;
    for mut summary in summaries {
        summary.dismiss().await?;
    }

    Ok(())
}

fn present(rows: &[Row]) -> Vec<Value> {
    let lines = Translations::of(&current_language());

    rows.iter().map(|row| present_row(row, &lines)).collect()
}

/// `presentRow`: the row's id and dates, then what its type says.
fn present_row(row: &Row, lines: &Translations) -> Value {
    let mut presented = json!({
        "id": row.id,
        "read_at": row.read_at.map(model_date::iso8601),
        "created_at": row.created_at.map(model_date::iso8601),
        "figure": null,
        "rarity": null,
        "icon": null,
    });
    let data = &row.data;
    let kind = match row.r#type.as_str() {
        MonthlySummaryReady::STORED_CLASS => monthly_summary_row(data, lines),
        AchievementUnlocked::STORED_CLASS => achievement_row(data, lines),
        AchievementsWelcome::STORED_CLASS => welcome_row(data, lines),
        MonthlySavingsGoalClosed::STORED_CLASS => monthly_savings_goal_row(data, lines),
        ForecastAlertRaised::STORED_CLASS => forecast_alert_row(data, lines),
        other => json!({
            "kind": "other",
            "title": other.rsplit('\\').next().unwrap_or(other),
            "body": null,
        }),
    };
    if let (Value::Object(presented), Value::Object(kind)) = (&mut presented, kind) {
        presented.extend(kind);
        presented.insert("url".to_owned(), json!(url_of(row)));
    }

    presented
}

/// Where a row leads: the report, the progress screen, the goal or the forecast; nowhere for a
/// kind the bell doesn't know.
fn url_of(row: &Row) -> Option<String> {
    let data = &row.data;
    let path = match row.r#type.as_str() {
        MonthlySummaryReady::STORED_CLASS => format!("/summaries/{}", data["summary_id"].as_str().unwrap_or_default()),
        AchievementUnlocked::STORED_CLASS | AchievementsWelcome::STORED_CLASS => "/progress".to_owned(),
        MonthlySavingsGoalClosed::STORED_CLASS => {
            format!(
                "/savings-goals/{}",
                data["savings_goal_id"].as_str().unwrap_or_default()
            )
        }
        ForecastAlertRaised::STORED_CLASS => "/forecast".to_owned(),
        _ => return None,
    };

    Some(laravel::url::to(&path))
}

/// The month of a `Y-m` in the request's language; this month when the row has none.
fn month_of(data: &Value, key: &str) -> String {
    let first = data[key]
        .as_str()
        .and_then(|month| format!("{month}-01").parse::<Date>().ok())
        .unwrap_or_else(|| laravel::now().date().first_of_month());

    month_name(first, &current_language()).to_owned()
}

/// `(int)` of a stored number.
#[allow(clippy::cast_possible_truncation, reason = "PHP's (int) truncates")]
fn whole(value: &Value) -> i64 {
    as_float(value) as i64
}

fn monthly_summary_row(data: &Value, lines: &Translations) -> Value {
    json!({
        "kind": "monthly_summary",
        "title": lines.line_with("Your :month summary is ready", &[("month", &month_of(data, "period"))]),
        "body": data["headline"].clone(),
    })
}

/// The medal's name and tier come from the catalog, so a reworded medal reads its new wording
/// everywhere; the figure travels as a number for the client to write, masked in privacy mode.
fn achievement_row(data: &Value, lines: &Translations) -> Value {
    let Some(definition) = data["key"].as_str().and_then(catalog::find) else {
        // A medal that has left the catalog: its row stays, and says only that something was
        // unlocked.
        return json!({
            "kind": "achievement",
            "title": lines.get("Achievement unlocked"),
            "body": null,
            "rarity": null,
            "icon": null,
            "figure": null,
        });
    };
    let currency = data["currency_code"].as_str().unwrap_or(catalog::FALLBACK_CURRENCY);

    json!({
        "kind": "achievement",
        "title": lines.get(definition.name),
        "body": lines.get(definition.rarity.label()),
        "rarity": definition.rarity.as_str(),
        "icon": definition.icon,
        "figure": progress::milestone(definition, currency),
    })
}

/// "Emergency fund: October goal met", the signed difference as a figure like a medal's.
fn monthly_savings_goal_row(data: &Value, lines: &Translations) -> Value {
    let month = month_of(data, "month");
    let goal = data["goal_name"].as_str().unwrap_or_default();
    let difference = whole(&data["difference"]);
    let met = !is_empty_value(&data["met"]);
    let streak = whole(&data["streak"]);
    let replace = [("goal", goal), ("month", month.as_str())];

    json!({
        "kind": "monthly_savings_goal",
        "title": if met {
            lines.line_with(":goal: :month goal met", &replace)
        } else {
            lines.line_with(":goal: :month goal missed", &replace)
        },
        "body": (met && streak > 1)
            .then(|| lines.line_with(":count months in a row", &[("count", &streak.to_string())])),
        "figure": (difference != 0).then(|| json!({
            "type": "money",
            "value": difference,
            "currency": data["currency_code"].as_str().unwrap_or(DEFAULT_GOAL_CURRENCY),
        })),
    })
}

/// "One of your accounts could run short in April": like the email, no amount and no account.
fn forecast_alert_row(data: &Value, lines: &Translations) -> Value {
    json!({
        "kind": "forecast_alert",
        "title": lines.line_with(
            "One of your accounts could run short in :month",
            &[("month", &month_of(data, "month"))],
        ),
        "body": lines.get("Open your forecast to get ahead of it."),
    })
}

fn welcome_row(data: &Value, lines: &Translations) -> Value {
    json!({
        "kind": "achievements_welcome",
        "title": lines.get("Achievements are here"),
        "body": lines.choice(
            "{1}We went through your history: one was already yours.|[2,*]We went through your history: :count were already yours.",
            whole(&data["count"]),
            &[],
        ),
    })
}
