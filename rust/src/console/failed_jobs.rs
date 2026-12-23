//! Laravel's `queue:failed`, `queue:retry`, `queue:forget` and `queue:flush` over PHP's `failed_jobs`
//! columns, in place of the framework's own, which read others. They list and delete the rows of
//! both backends; `queue:retry` leaves a row PHP queued to PHP's, whose job no Rust worker can run.
//!
//! `queue:retry` has no `--range`: it picks numeric ids, and PHP's failed jobs go by their `uuid`.

use laravel::console::{Console, command};
use laravel::time::{SignedDuration, Timestamp};
use serde::Serialize;

use super::php_output::Components;
use crate::queue::php_database::PhpDatabaseQueue;

/// The connection whose settings say where `failed_jobs` is.
const CONNECTION: &str = "database";

#[derive(Serialize)]
struct ListedJob<'a> {
    id: &'a str,
    connection: &'a str,
    queue: &'a str,
    class: String,
    failed_at: String,
}

/// List all of the failed queue jobs.
#[command("queue:failed")]
pub async fn list_failed_jobs(
    /// Only list the failed jobs for the specified queue.
    #[arg(long)]
    queue: Option<String>,
    /// Output the failed jobs as JSON.
    #[arg(long)]
    json: bool,
    console: &mut Console,
) -> laravel::Result<()> {
    let jobs = PhpDatabaseQueue::configured(CONNECTION)?
        .failed(given(queue.as_deref()))
        .await?;
    let listed: Vec<ListedJob<'_>> = jobs
        .iter()
        .map(|job| ListedJob {
            id: &job.uuid,
            connection: &job.connection,
            queue: &job.queue,
            class: job.class(),
            failed_at: job.failed_at.strftime("%Y-%m-%d %H:%M:%S").to_string(),
        })
        .collect();

    if json {
        console.line(crate::support::php_json::encode(&serde_json::to_value(&listed)?));

        return Ok(());
    }

    let mut output = Components::new(console);
    if listed.is_empty() {
        output.info_badge("No failed jobs found.");

        return Ok(());
    }

    output.new_line();
    for job in &listed {
        output.two_column_detail(
            &format!("{} {}", job.failed_at, job.id),
            format!("{}@{} {}", job.connection, job.queue, job.class).trim_end(),
        );
    }
    output.new_line();

    Ok(())
}

/// Retry a failed queue job.
///
/// Fails when a job is one PHP queued, which stays in `failed_jobs`.
#[command("queue:retry")]
pub async fn retry_failed_jobs(
    /// The ID of the failed job or "all" to retry all jobs.
    id: Vec<String>,
    /// Retry all of the failed jobs for the specified queue.
    #[arg(long)]
    queue: Option<String>,
    console: &mut Console,
) -> laravel::Result<u8> {
    let failed = PhpDatabaseQueue::configured(CONNECTION)?;
    let mut output = Components::new(console);

    let ids = if id == ["all"] {
        failed.failed_ids(None).await?
    } else if let Some(queue) = given(queue.as_deref()) {
        let ids = failed.failed_ids(Some(queue)).await?;
        if ids.is_empty() {
            output.error_badge(&format!("Unable to find failed jobs for queue [{queue}]."));
        }
        ids
    } else {
        let mut ids: Vec<String> = Vec::new();
        for id in id {
            if given(Some(&id)).is_some() && !ids.contains(&id) {
                ids.push(id);
            }
        }
        ids
    };
    if ids.is_empty() {
        output.info_badge("No retryable jobs found.");

        return Ok(0);
    }

    output.info_badge("Pushing failed queue jobs back onto the queue.");
    let mut refused = false;
    for id in ids {
        let Some(job) = failed.find_failed(&id).await? else {
            output.error_badge(&format!("Unable to find failed job with ID [{id}]."));
            continue;
        };
        if !job.is_rusts() {
            output.error_badge(&format!(
                "Failed job [{id}] was queued by the PHP app, so Rust can't run it. While PHP's workers run, retry it with PHP's queue:retry; after the cutover, run its work again from Rust."
            ));
            refused = true;
            continue;
        }

        PhpDatabaseQueue::configured(&job.connection)?.retry(&job).await?;
        output.done(&id);
    }
    output.new_line();

    Ok(u8::from(refused))
}

/// Delete a failed queue job.
#[command("queue:forget")]
pub async fn forget_failed_jobs(
    /// The IDs of the failed jobs.
    #[arg(required = true)]
    id: Vec<String>,
    console: &mut Console,
) -> laravel::Result<u8> {
    let failed = PhpDatabaseQueue::configured(CONNECTION)?;
    let mut output = Components::new(console);
    let mut missing = false;
    for id in id {
        if failed.forget_failed(&id).await? {
            output.info_badge(&format!("Failed job [{id}] deleted successfully."));
        } else {
            output.error_badge(&format!("No failed job matches the ID [{id}]."));
            missing = true;
        }
    }

    Ok(u8::from(missing))
}

/// Flush the failed queue jobs.
#[command("queue:flush")]
pub async fn flush_failed_jobs(
    /// The number of hours to retain failed job data. As in PHP, 0 retains none.
    #[arg(long)]
    hours: Option<u32>,
    /// Flush all of the failed jobs for the specified queue.
    #[arg(long)]
    queue: Option<String>,
    console: &mut Console,
) -> laravel::Result<()> {
    let hours = hours.filter(|hours| *hours > 0);
    let until = hours.map(|hours| {
        laravel::now()
            .timestamp()
            .checked_sub(SignedDuration::from_hours(hours.into()))
            .map_or(Timestamp::UNIX_EPOCH, |until| until.max(Timestamp::UNIX_EPOCH))
    });
    PhpDatabaseQueue::configured(CONNECTION)?
        .flush_failed(until, queue.as_deref())
        .await?;

    let message = match (hours, given(queue.as_deref())) {
        (Some(hours), Some(queue)) => {
            format!(
                "All jobs on the [{queue}] queue that failed more than {hours} hours ago have been deleted successfully."
            )
        }
        (Some(hours), None) => {
            format!("All jobs that failed more than {hours} hours ago have been deleted successfully.")
        }
        (None, Some(queue)) => format!("All failed jobs on the [{queue}] queue have been deleted successfully."),
        (None, None) => "All failed jobs deleted successfully.".to_owned(),
    };
    Components::new(console).info_badge(&message);

    Ok(())
}

/// What PHP takes as given: neither nothing nor `0`.
fn given(value: Option<&str>) -> Option<&str> {
    value.filter(|value| !value.is_empty() && *value != "0")
}
