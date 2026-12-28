//! `integration-requests:review`: the admin's verdict on what users asked the app to connect to.

use laravel::console::{Console, command};
use laravel::db;
use laravel::str::Uuid;
use laravel::time::Timestamp;

use crate::enums::IntegrationRequestStatus;
use crate::models::IntegrationRequest;
use crate::support::strings;

/// The statuses a request can be moved to, by the name the admin picks.
const DECISIONS: [(&str, IntegrationRequestStatus); 5] = [
    ("approve", IntegrationRequestStatus::Approved),
    ("in progress", IntegrationRequestStatus::InProgress),
    ("reject", IntegrationRequestStatus::Rejected),
    ("not doable", IntegrationRequestStatus::NotDoable),
    ("done", IntegrationRequestStatus::Done),
];

/// A pending request's extra answer, and its default: leave it for later.
const SKIP: &str = "skip";

fn decision_names() -> impl Iterator<Item = &'static str> {
    DECISIONS.iter().map(|(name, _)| *name)
}

/// A request as the table lists it, with its author even when they deleted their account.
#[derive(db::FromRow)]
struct Row {
    id: Uuid,
    name: String,
    url: String,
    status: IntegrationRequestStatus,
    email: Option<String>,
    votes_count: i64,
    created_at: Option<Timestamp>,
}

impl Row {
    fn cells(&self) -> [String; 6] {
        [
            self.name.clone(),
            self.url.clone(),
            self.status.label().to_owned(),
            self.email.clone().unwrap_or_default(),
            self.votes_count.to_string(),
            self.created_at
                .map_or_else(|| "—".to_owned(), |at| at.strftime("%Y-%m-%d").to_string()),
        ]
    }
}

/// Review integration requests and change their status
// @parity command:integration-requests:review
#[command("integration-requests:review")]
pub async fn review_integration_requests(
    /// Pick any request from the full list and change its status
    #[arg(long)]
    all: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    if all {
        review_any(console).await
    } else {
        review_pending(console).await
    }
}

async fn review_pending(console: &mut Console) -> laravel::Result<u8> {
    let pending = rows(true).await?;
    if pending.is_empty() {
        console.info("No pending integration requests.");
        return Ok(0);
    }

    print_table(console, &pending);

    let mut changed = 0;
    for row in &pending {
        let decision = console
            .choice(
                format!("Review \"{}\" ({})", row.name, row.url),
                decision_names().chain([SKIP]),
            )
            .default(SKIP)
            .await?;
        if apply(console, row.id, &decision).await?.is_some() {
            changed += 1;
        }
    }

    console.info(format!("Done. Updated {changed} of {} requests.", pending.len()));
    Ok(0)
}

async fn review_any(console: &mut Console) -> laravel::Result<u8> {
    let requests = rows(false).await?;
    if requests.is_empty() {
        console.info("No integration requests.");
        return Ok(0);
    }

    console.table(
        ["#", "Name", "URL", "Status", "Submitted by", "Votes", "Created"],
        requests.iter().enumerate().map(|(index, row)| {
            let [name, url, status, email, votes, created] = row.cells();
            [(index + 1).to_string(), name, url, status, email, votes, created]
        }),
    );

    let answer = console.ask("Which request do you want to update? (number)").await?;
    let Some(row) = cast_to_int(&answer)
        .checked_sub(1)
        .and_then(|index| usize::try_from(index).ok())
        .and_then(|index| requests.get(index))
    else {
        console.error("That number is not on the list.");
        return Ok(1);
    };

    let decision = console
        .choice(format!("New status for \"{}\"", row.name), decision_names())
        .await?;
    if let Some(status) = apply(console, row.id, &decision).await? {
        console.info(format!("\"{}\" is now {}.", row.name, status.label()));
    }

    Ok(0)
}

/// Moves the request to the status the decision names, asking for the comment it takes.
async fn apply(console: &mut Console, id: Uuid, decision: &str) -> laravel::Result<Option<IntegrationRequestStatus>> {
    let Some(status) = status_for(decision) else {
        return Ok(None);
    };
    let comment = comment_for(console, status).await?;
    let Some(mut request) = IntegrationRequest::find(id).await? else {
        return Ok(None);
    };
    request.review(status, comment.as_deref()).await?;

    Ok(Some(status))
}

/// The status a decision names; none for `skip`.
fn status_for(decision: &str) -> Option<IntegrationRequestStatus> {
    DECISIONS
        .iter()
        .find(|(name, _)| *name == decision)
        .map(|(_, status)| *status)
}

/// The public comment a status takes: required for `not doable`, optional where it is kept.
async fn comment_for(console: &mut Console, status: IntegrationRequestStatus) -> laravel::Result<Option<String>> {
    if status.requires_comment() {
        let mut comment = console
            .ask("Why is this integration not doable? (shown to users)")
            .await?;
        while strings::trim(&comment).is_empty() {
            comment = console
                .ask("A comment is required to mark an integration as not doable")
                .await?;
        }
        return Ok(Some(comment));
    }

    if status.keeps_comment() {
        let comment = console
            .ask("Add a comment for this request (optional, shown to users)")
            .await?;
        return Ok(Some(comment).filter(|comment| !comment.is_empty() && comment != "0"));
    }

    Ok(None)
}

fn print_table(console: &mut Console, rows: &[Row]) {
    console.table(
        ["Name", "URL", "Status", "Submitted by", "Votes", "Created"],
        rows.iter().map(Row::cells),
    );
}

/// The requests oldest first, the pending ones only or all of them, each with its vote count and
/// its author's address (soft-deleted authors included).
async fn rows(pending_only: bool) -> laravel::Result<Vec<Row>> {
    db::query!(
        "SELECT integration_requests.id, integration_requests.name, integration_requests.url,
                integration_requests.status, users.email, integration_requests.created_at,
                (SELECT COUNT(*) FROM integration_request_votes
                  WHERE integration_request_votes.integration_request_id = integration_requests.id) AS votes_count
           FROM integration_requests
           LEFT JOIN users ON users.id = integration_requests.user_id
          WHERE {pending_only} = FALSE OR integration_requests.status = 'pending'
          ORDER BY integration_requests.created_at"
    )
    .select_as()
    .await
}

/// PHP's `(int)` on an answer: its leading digits, `0` when there are none.
fn cast_to_int(answer: &str) -> i64 {
    let trimmed = answer.trim_start();
    let (sign, digits) = match trimmed.strip_prefix('-') {
        Some(rest) => (-1, rest),
        None => (1, trimmed.strip_prefix('+').unwrap_or(trimmed)),
    };
    let digits: String = digits.chars().take_while(char::is_ascii_digit).collect();

    digits.parse::<i64>().map_or(0, |number| sign * number)
}

#[cfg(test)]
mod tests {
    use super::cast_to_int;

    #[test]
    fn an_answer_is_read_as_php_casts_it_to_an_integer() {
        assert_eq!(cast_to_int("2"), 2);
        assert_eq!(cast_to_int(" 3rd"), 3);
        assert_eq!(cast_to_int("abc"), 0);
        assert_eq!(cast_to_int(""), 0);
        assert_eq!(cast_to_int("-1"), -1);
    }
}
