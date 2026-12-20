//! The admin pages' tests. So far the sign-up chart (`SignupChartTest.php`), in [`signup_chart`].

#[path = "admin/signup_chart.rs"]
mod signup_chart;

use std::sync::{Arc, Mutex};

use app::models::{User, UserActiveDay};
use app::services::signup_chart::signup_chart;
use app::support::period_selection::PeriodSelection;
use laravel::db;
use laravel::model::create;
use laravel::time::Timestamp;
use laravel::time::civil::Date;
use serde_json::Value;

async fn user_created_at(at: &str) -> laravel::Result<User> {
    create!(User::factory() { created_at: Some(at.parse::<Timestamp>()?) }).await
}

async fn users_created_at(count: usize, at: &str) -> laravel::Result<()> {
    for _ in 0..count {
        user_created_at(at).await?;
    }

    Ok(())
}

async fn active_on(user: &User, date: &str) -> laravel::Result<()> {
    create!(UserActiveDay {
        user_id: user.id,
        date: date.parse::<Date>()?
    })
    .await?;

    Ok(())
}

async fn chart(period_type: &str, period: Option<&str>) -> laravel::Result<Value> {
    signup_chart(&PeriodSelection::new(Some(period_type), period)).await
}

fn record_queries() -> Arc<Mutex<Vec<String>>> {
    let queries = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&queries);
    db::listen(move |query| {
        if let Ok(mut log) = log.lock() {
            log.push(query.sql.clone());
        }
    });

    queries
}

fn point<'a>(chart: &'a Value, start: &str) -> &'a Value {
    chart["points"]
        .as_array()
        .and_then(|points| points.iter().find(|point| point["start"] == start))
        .unwrap_or_else(|| panic!("no point starts on {start}"))
}

fn sum(chart: &Value, pick: impl Fn(&Value) -> &Value) -> i64 {
    chart["points"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|point| pick(point).as_i64())
        .sum()
}
