//! Every case of `fixtures/admin-overview-by-php.json` replayed here: the same users, activity,
//! newsletters, integration requests and votes, under PHP's own ids, at the same time; then the
//! admin opening `/admin` with the same query and the same page of `/admin/users`, and every prop
//! PHP answered with compared whole.

use app::models::User;
use laravel::db;
use laravel::model::create;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde::Deserialize;
use serde_json::{Map, Value, json};

use super::admin_app;
use crate::support::first_difference;

#[derive(Deserialize)]
struct Case {
    now: String,
    users: Vec<UserRow>,
    active_days: Vec<Map<String, Value>>,
    newsletters: Vec<Map<String, Value>>,
    integration_requests: Vec<Map<String, Value>>,
    votes: Vec<Map<String, Value>>,
    visits: Vec<Visit>,
}

#[derive(Deserialize)]
pub(super) struct UserRow {
    id: Uuid,
    name: String,
    email: String,
    locale: Option<String>,
    currency_code: String,
    created_at: String,
    last_active_at: Option<String>,
    deleted_at: Option<String>,
}

#[derive(Deserialize)]
struct Visit {
    uri: String,
    status: u16,
    props: Option<Map<String, Value>>,
}

/// A `Y-m-d H:i:s` column value, as MySQL hands it to PHP, read as UTC.
fn timestamp(text: &str) -> laravel::Result<Timestamp> {
    Ok(format!("{}Z", text.replace(' ', "T")).parse()?)
}

/// The same rows PHP made, under the same ids. Returns the admin.
async fn restore(case: &Case) -> laravel::Result<User> {
    let admin = restore_users(&case.users).await?;
    for (table, rows) in [
        ("user_active_days", &case.active_days),
        ("newsletters", &case.newsletters),
        ("integration_requests", &case.integration_requests),
        ("integration_request_votes", &case.votes),
    ] {
        for row in rows {
            insert(table, row).await?;
        }
    }

    Ok(admin)
}

/// The users PHP made, under the same ids, deleted ones included. Returns the admin.
pub(super) async fn restore_users(users: &[UserRow]) -> laravel::Result<User> {
    let mut admin = None;
    for row in users {
        let user = create!(User::factory() {
            id: row.id,
            name: row.name.as_str(),
            email: row.email.as_str(),
            locale: row.locale.clone(),
            currency_code: row.currency_code.as_str(),
            created_at: Some(timestamp(&row.created_at)?),
            updated_at: Some(timestamp(&row.created_at)?),
            last_active_at: row.last_active_at.as_deref().map(timestamp).transpose()?,
            deleted_at: row.deleted_at.as_deref().map(timestamp).transpose()?,
        })
        .await?;
        if row.email == "admin@whisper.test" {
            admin = Some(user);
        }
    }

    admin.ok_or_else(|| laravel::Error::msg("every case has its admin"))
}

/// A row exactly as PHP wrote it: the generator's columns are all strings or nulls.
pub(super) async fn insert(table: &str, row: &Map<String, Value>) -> laravel::Result<()> {
    let columns = row.keys().map(String::as_str).collect::<Vec<_>>().join(", ");
    let placeholders = vec!["?"; row.len()].join(", ");
    // Only the fixture's own table and column names go into the SQL.
    let mut query = db::default_connection()?.query(db::AssertSqlSafe(format!(
        "insert into {table} ({columns}) values ({placeholders})"
    )));
    for value in row.values() {
        query = query.bind(value.as_str().map(str::to_owned));
    }
    query.insert().await?;

    Ok(())
}

/// A list of users with its ties settled. PHP orders users by `created_at` alone, so users who
/// signed up in the same second come in whatever order MySQL's sort leaves them, on either side:
/// within a tie the rows are sorted by id, and where a page or the five-row cut goes through a tie
/// only the time counts.
fn settled(rows: &[Value], case: &Case) -> Vec<Value> {
    let mut rows = rows.to_vec();
    let key = |user: &Value| {
        (
            user["created_at"].as_str().unwrap_or_default().to_owned(),
            user["id"].to_string(),
        )
    };
    rows.sort_by(|a, b| {
        let (a, b) = (key(a), key(b));
        b.0.cmp(&a.0).then(a.1.cmp(&b.1))
    });

    let live_at = |at: &Value| {
        case.users
            .iter()
            .filter(|user| user.deleted_at.is_none())
            .filter(|user| at.as_str() == Some(format!("{}+00:00", user.created_at.replace(' ', "T")).as_str()))
            .count()
    };
    let edges = [rows.first(), rows.last()]
        .into_iter()
        .flatten()
        .map(|row| row["created_at"].clone())
        .filter(|at| live_at(at) > 1)
        .collect::<Vec<_>>();
    for row in &mut rows {
        if edges.contains(&row["created_at"]) {
            *row = json!({ "created_at": row["created_at"] });
        }
    }

    rows
}

/// The prop with its user lists settled ([`settled`]).
fn comparable(name: &str, value: &Value, case: &Case) -> Value {
    let mut value = value.clone();
    let rows = match name {
        "latestUsers" => Some(&mut value),
        "users" => value.get_mut("data"),
        _ => None,
    };
    if let Some(rows) = rows {
        let list = rows.as_array().cloned().unwrap_or_default();
        *rows = Value::Array(settled(&list, case));
    }

    value
}

#[laravel::test(app = admin_app)]
async fn the_admin_pages_match_php_over_random_users_and_periods(app: Application) -> laravel::Result<()> {
    let cases: Vec<Case> = serde_json::from_str(include_str!("../../fixtures/admin-overview-by-php.json"))?;
    assert!(cases.len() >= 50, "the fixture has {} cases", cases.len());

    for (index, case) in cases.iter().enumerate() {
        for table in ["user_active_days", "newsletters", "integration_requests", "users"] {
            db::table(table).delete().await?;
        }
        app.travel_to(case.now.parse::<Timestamp>()?);
        let admin = restore(case).await?;

        for visit in &case.visits {
            let response = app.get(&visit.uri).acting_as(&admin).await;
            assert_eq!(response.status().as_u16(), visit.status, "case {index}: {}", visit.uri);
            let Some(expected) = &visit.props else {
                continue;
            };

            let page = response.assert_inertia();
            for (name, expected) in expected {
                let actual = comparable(name, page.prop(name).unwrap_or(&Value::Null), case);
                let expected = comparable(name, expected, case);
                if let Some(difference) = first_difference(name, &actual, &expected) {
                    panic!("case {index} ({} at {}): {difference}", visit.uri, case.now);
                }
            }
        }
    }

    Ok(())
}
