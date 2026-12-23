//! `queue:failed`, `queue:retry`, `queue:forget` and `queue:flush` against what PHP's do over the same
//! rows: `fixtures/failed-jobs-by-php.json`.

use laravel::db::{self, values};
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::DateTime;
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
struct Fixture {
    now: DateTime,
    cases: Vec<Case>,
}

#[derive(Deserialize)]
struct Case {
    rows: Vec<FailedRow>,
    command: String,
    exit: u8,
    output: String,
    left: Vec<String>,
    jobs: Vec<JobRow>,
}

#[derive(Deserialize)]
struct FailedRow {
    uuid: String,
    connection: String,
    queue: String,
    payload: String,
    exception: String,
    failed_at: DateTime,
}

#[derive(Debug, PartialEq, Deserialize)]
struct JobRow {
    queue: String,
    payload: String,
    attempts: i64,
    reserved_at: Option<i64>,
    available_at: i64,
    created_at: i64,
}

fn utc(time: DateTime) -> laravel::Result<Timestamp> {
    Ok(time.in_tz("UTC")?.timestamp())
}

/// The output without the time PHP says each retry took, nor the dots that make room for it.
fn untimed(output: &str) -> String {
    output
        .lines()
        .map(|line| match line.strip_suffix(" DONE") {
            Some(task) => format!("  {} DONE\n", task.split_whitespace().next().unwrap_or_default()),
            None => format!("{line}\n"),
        })
        .collect()
}

async fn queued() -> laravel::Result<Vec<JobRow>> {
    let rows: Vec<(String, String, i64, Option<i64>, i64, i64)> = db::table("jobs")
        .select([
            "queue",
            "payload",
            "attempts",
            "reserved_at",
            "available_at",
            "created_at",
        ])
        .order_by("id")
        .get()
        .await?;

    Ok(rows
        .into_iter()
        .map(
            |(queue, payload, attempts, reserved_at, available_at, created_at)| JobRow {
                queue,
                payload,
                attempts,
                reserved_at,
                available_at,
                created_at,
            },
        )
        .collect())
}

#[laravel::test]
async fn the_failed_job_commands_do_what_phps_do(app: Application) -> laravel::Result<()> {
    let fixture: Fixture = serde_json::from_str(include_str!("../fixtures/failed-jobs-by-php.json"))?;
    let now = utc(fixture.now)?;
    app.travel_to(now);

    for (index, case) in fixture.cases.into_iter().enumerate() {
        let context = format!("case {index}: {}", case.command);
        db::table("failed_jobs").delete().await?;
        db::table("jobs").delete().await?;
        for row in case.rows {
            db::table("failed_jobs")
                .insert(values! {
                    uuid: row.uuid,
                    connection: row.connection,
                    queue: row.queue,
                    payload: row.payload,
                    exception: row.exception,
                    failed_at: utc(row.failed_at)?,
                })
                .await?;
        }

        let ran = app.command(&case.command).await;
        ran.assert_exit_code(case.exit);
        assert_eq!(untimed(ran.output()), untimed(&case.output), "{context}");

        let left: Vec<String> = db::table("failed_jobs").order_by("id").pluck("uuid").await?;
        assert_eq!(left, case.left, "{context}");

        // The window of a job's `retry_until`, which starts over on Rust alone.
        let mut jobs = queued().await?;
        let mut expected = case.jobs;
        for job in jobs.iter_mut().chain(&mut expected) {
            let mut payload: Value = serde_json::from_str(&job.payload)?;
            payload["dispatched_at"] = Value::Null;
            job.payload = payload.to_string();
        }
        assert_eq!(jobs, expected, "{context}");
    }

    Ok(())
}

#[laravel::test]
async fn a_failed_mail_is_listed_by_its_mailable(app: Application) -> laravel::Result<()> {
    fail_job(json!({
        "job": "laravel.mail.deliver.v1",
        "display_name": "app::mail::WelcomeEmail",
        "data": "encrypted",
        "dispatched_at": 1,
    }))
    .await?;

    let ran = app.command("queue:failed").await;

    assert!(
        ran.output().contains("database@emails app::mail::WelcomeEmail"),
        "{}",
        ran.output()
    );

    Ok(())
}

#[laravel::test]
async fn flushing_what_failed_before_any_date_deletes_nothing(app: Application) -> laravel::Result<()> {
    fail_job(json!({ "job": "app::jobs::Any", "dispatched_at": 1 })).await?;

    app.command("queue:flush --hours=4294967295").await.assert_successful();

    assert_eq!(db::table("failed_jobs").count().await?, 1);

    Ok(())
}

async fn fail_job(payload: Value) -> laravel::Result<()> {
    db::table("failed_jobs")
        .insert(values! {
            uuid: "0b6f1c9e-5f3e-4d7a-9f1e-2c3d4e5f6a7b",
            connection: "database",
            queue: "emails",
            payload: payload.to_string(),
            exception: "the mail server didn't answer",
            failed_at: laravel::now(),
        })
        .await?;

    Ok(())
}
