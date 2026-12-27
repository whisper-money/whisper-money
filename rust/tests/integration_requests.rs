//! The integration-requests board, ported from the PHP app's `tests/Feature/IntegrationRequestTest.php`:
//! proposing an integration, voting for one and taking the vote back, a few actions a month.

use app::enums::IntegrationRequestStatus;
use app::models::{IntegrationRequest, IntegrationRequestVote, User};
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::time::ToSpan;
use serde_json::json;

/// With subscriptions on, a new user is on the free plan: three actions a month.
fn app_with_subscriptions() -> Application {
    app::testing::configure()
        .with_env("SUBSCRIPTIONS_ENABLED", "true")
        .with_env("ADMIN_EMAIL", "admin@whisper.test")
        .create()
}

async fn approved() -> laravel::Result<IntegrationRequest> {
    IntegrationRequest::factory()
        .with_status(IntegrationRequestStatus::Approved)
        .create()
        .await
}

fn vote_url(request: &IntegrationRequest) -> String {
    format!("/integration-requests/{}/vote", request.id)
}

#[laravel::test]
async fn the_board_url_renders_the_dashboard_with_the_drawer_open(app: Application) -> laravel::Result<()> {
    let user = User::factory().onboarded().create().await?;

    app.get("/integration-requests")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("dashboard")
        .equals("openIntegrationRequests", true);
    app.get("/integration-requests").await.assert_redirect();

    Ok(())
}

#[laravel::test(app = app_with_subscriptions)]
async fn creating_a_request_votes_for_it_and_costs_two_actions(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    app.post("/integration-requests")
        .acting_as(&user)
        .json(json!({ "name": "Revolut", "url": "https://revolut.com" }))
        .await
        .assert_created()
        .assert_json_path("actionsRemaining", 1)
        .assert_json_path("requests.0.name", "Revolut")
        .assert_json_path("requests.0.status", "pending")
        .assert_json_path("requests.0.votes_count", 1)
        .assert_json_path("requests.0.has_voted", true)
        .assert_json_path("requests.0.can_unvote", true);

    app.post("/integration-requests")
        .acting_as(&user)
        .json(json!({ "name": "N26", "url": "https://n26.com" }))
        .await
        .assert_unprocessable()
        .assert_json_path(
            "message",
            "You have reached your monthly limit of 3 integration actions. Try again next month.",
        );

    Ok(())
}

#[laravel::test]
async fn a_request_needs_a_name_and_an_address(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    app.post("/integration-requests")
        .acting_as(&user)
        .json(json!({ "name": "", "url": "not-a-url" }))
        .await
        .assert_unprocessable()
        .assert_json_path("errors.name.0", "The name field is required.")
        .assert_json_path("errors.url.0", "The url field must be a valid URL.");
    app.post("/integration-requests")
        .acting_as(&user)
        .json(json!({ "name": "Revolut", "url": "not-a-url" }))
        .await
        .assert_unprocessable()
        .assert_json_path("errors.url.0", "The url field must be a valid URL.");

    Ok(())
}

#[laravel::test]
async fn a_request_is_stored_trimmed_and_a_blank_or_oversized_one_refused(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    app.post("/integration-requests")
        .acting_as(&user)
        .json(json!({ "name": "  ", "url": ["https://revolut.com"] }))
        .await
        .assert_unprocessable()
        .assert_json_path("errors.name.0", "The name field is required.")
        .assert_json_path("errors.url.0", "The url field must be a valid URL.")
        .assert_json_count_at("errors.url", 1);
    app.post("/integration-requests")
        .acting_as(&user)
        .json(json!({ "name": "Revolut", "url": format!("https://x.com/{}", "a".repeat(2035)) }))
        .await
        .assert_unprocessable()
        .assert_json_path(
            "errors.url.0",
            "The url field must not be greater than 2048 characters.",
        );
    app.post("/integration-requests")
        .acting_as(&user)
        .json(json!({ "name": " Revolut ", "url": " https://revolut.com " }))
        .await
        .assert_created()
        .assert_json_path("requests.0.name", "Revolut")
        .assert_json_path("requests.0.url", "https://revolut.com");

    Ok(())
}

#[laravel::test(app = app_with_subscriptions)]
async fn votes_add_up_until_the_month_runs_out_and_one_can_be_taken_back(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let request = approved().await?;

    for (votes, remaining) in [(1, 2), (2, 1), (3, 0)] {
        app.post(vote_url(&request))
            .acting_as(&user)
            .await
            .assert_ok()
            .assert_json_path("requests.0.votes_count", votes)
            .assert_json_path("actionsRemaining", remaining);
    }
    app.post(vote_url(&request))
        .acting_as(&user)
        .await
        .assert_unprocessable();

    app.delete(vote_url(&request))
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_json_path("requests.0.votes_count", 2)
        .assert_json_path("actionsRemaining", 1);

    Ok(())
}

#[laravel::test(app = app_with_subscriptions)]
async fn a_vote_of_an_earlier_month_stays(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let request = approved().await?;
    let mut vote = create!(IntegrationRequestVote {
        integration_request_id: request.id,
        user_id: user.id,
    })
    .await?;
    let last_month = laravel::now().timestamp().checked_sub(32.hours() * 24)?;
    update!(vote {
        created_at: Some(last_month)
    })
    .await?;

    app.delete(vote_url(&request))
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_json_path("requests.0.votes_count", 1)
        .assert_json_path("requests.0.has_voted", true)
        .assert_json_path("requests.0.can_unvote", false)
        .assert_json_path("actionsRemaining", 3);

    Ok(())
}

#[laravel::test(app = app_with_subscriptions)]
async fn the_admin_has_no_cap_and_their_requests_need_no_review(app: Application) -> laravel::Result<()> {
    let admin = create!(User::factory() { email: "admin@whisper.test" }).await?;
    for _ in 0..5 {
        create!(IntegrationRequest::factory() { user_id: admin.id }).await?;
    }

    app.post("/integration-requests")
        .acting_as(&admin)
        .json(json!({ "name": "Revolut", "url": "https://revolut.com" }))
        .await
        .assert_created()
        .assert_json_path("actionsRemaining", 3);

    let created = IntegrationRequest::query()
        .filter(IntegrationRequest::name.eq("Revolut"))
        .first()
        .await?
        .expect("the admin's request");
    assert_eq!(created.status, IntegrationRequestStatus::Approved);

    Ok(())
}

#[laravel::test]
async fn the_board_lists_the_public_requests_and_the_readers_pending_ones_closed_last(
    app: Application,
) -> laravel::Result<()> {
    let reader = User::factory().create().await?;
    create!(IntegrationRequest::factory() { name: "Someone else's", status: IntegrationRequestStatus::Pending })
        .await?;
    create!(IntegrationRequest::factory() { name: "Mine", user_id: reader.id }).await?;
    create!(IntegrationRequest::factory() { name: "Rejected", status: IntegrationRequestStatus::Rejected }).await?;
    let closed = IntegrationRequest::factory().not_doable().create().await?;
    let open = approved().await?;
    create!(IntegrationRequestVote {
        integration_request_id: closed.id,
        user_id: reader.id
    })
    .await?;

    app.get("/integration-requests/data")
        .acting_as(&reader)
        .await
        .assert_ok()
        .assert_json_count_at("requests", 3)
        .assert_json_path("requests.2.id", closed.id.to_string())
        .assert_json_path("requests.2.comment", closed.comment.clone())
        .assert_json_path("requests.2.has_voted", true)
        .assert_json_missing_path("requests.0.user_id")
        .assert_json_missing_path("requests.0.updated_at");
    let names: Vec<String> = app.get("/integration-requests/data").acting_as(&reader).await.json()["requests"]
        .as_array()
        .expect("the board")
        .iter()
        .map(|request| request["name"].as_str().unwrap_or_default().to_owned())
        .collect();
    assert!(names.contains(&"Mine".to_owned()) && names.contains(&open.name));

    Ok(())
}

#[laravel::test]
async fn a_closed_request_or_someone_elses_pending_one_takes_no_votes(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let pending = IntegrationRequest::factory().create().await?;
    let done = IntegrationRequest::factory()
        .with_status(IntegrationRequestStatus::Done)
        .create()
        .await?;
    let own_done =
        create!(IntegrationRequest::factory() { user_id: user.id, status: IntegrationRequestStatus::Done }).await?;

    app.post(vote_url(&pending)).acting_as(&user).await.assert_not_found();
    app.post(vote_url(&done)).acting_as(&user).await.assert_not_found();
    app.post(vote_url(&own_done)).acting_as(&user).await.assert_not_found();
    app.delete(vote_url(&done)).acting_as(&user).await.assert_not_found();

    let in_progress = IntegrationRequest::factory()
        .with_status(IntegrationRequestStatus::InProgress)
        .create()
        .await?;
    app.post(vote_url(&in_progress)).acting_as(&user).await.assert_ok();

    Ok(())
}

async fn fresh(request: &IntegrationRequest) -> laravel::Result<IntegrationRequest> {
    Ok(IntegrationRequest::find(request.id).await?.expect("the request"))
}

#[laravel::test]
async fn the_review_command_moves_a_pending_request_to_the_chosen_status(app: Application) -> laravel::Result<()> {
    let revolut = create!(IntegrationRequest::factory() { name: "Revolut" }).await?;
    let spam = create!(IntegrationRequest::factory() { name: "Spam" }).await?;
    let skipped = create!(IntegrationRequest::factory() { name: "Later" }).await?;
    let question = |request: &IntegrationRequest| format!("Review \"{}\" ({})", request.name, request.url);

    app.command("integration-requests:review")
        .expects_choice(question(&revolut), "approve")
        .expects_choice(question(&spam), "reject")
        .expects_choice(question(&skipped), "skip")
        .await
        .assert_successful()
        .assert_output_contains("Revolut")
        .assert_error_output_contains("Done. Updated 2 of 3 requests.");

    assert_eq!(fresh(&revolut).await?.status, IntegrationRequestStatus::Approved);
    assert_eq!(fresh(&spam).await?.status, IntegrationRequestStatus::Rejected);
    assert_eq!(fresh(&skipped).await?.status, IntegrationRequestStatus::Pending);

    Ok(())
}

#[laravel::test]
async fn the_review_command_reports_when_there_is_nothing_to_review(app: Application) {
    app.command("integration-requests:review")
        .await
        .assert_successful()
        .assert_error_output_contains("No pending integration requests.");
}

#[laravel::test]
async fn the_review_command_marks_a_request_not_doable_with_a_comment(app: Application) -> laravel::Result<()> {
    let request = create!(IntegrationRequest::factory() { name: "Hard Bank" }).await?;

    app.command("integration-requests:review")
        .expects_choice(format!("Review \"Hard Bank\" ({})", request.url), "not doable")
        .expects_question("Why is this integration not doable? (shown to users)", " ")
        .expects_question(
            "A comment is required to mark an integration as not doable",
            "No public API available.",
        )
        .await
        .assert_successful();

    let request = fresh(&request).await?;
    assert_eq!(request.status, IntegrationRequestStatus::NotDoable);
    assert_eq!(request.comment.as_deref(), Some("No public API available."));

    Ok(())
}

#[laravel::test]
async fn the_review_command_with_all_moves_any_request_with_the_comment_its_status_keeps(
    app: Application,
) -> laravel::Result<()> {
    let approved = create!(IntegrationRequest::factory() {
        name: "Revolut",
        status: IntegrationRequestStatus::Approved,
    })
    .await?;

    app.command("integration-requests:review --all")
        .expects_question("Which request do you want to update? (number)", "1")
        .expects_choice("New status for \"Revolut\"", "in progress")
        .expects_question(
            "Add a comment for this request (optional, shown to users)",
            "Building it now.",
        )
        .await
        .assert_successful()
        .assert_error_output_contains("\"Revolut\" is now In progress.");
    let request = fresh(&approved).await?;
    assert_eq!(request.status, IntegrationRequestStatus::InProgress);
    assert_eq!(request.comment.as_deref(), Some("Building it now."));

    app.command("integration-requests:review --all")
        .expects_question("Which request do you want to update? (number)", "1")
        .expects_choice("New status for \"Revolut\"", "done")
        .await
        .assert_successful();
    let request = fresh(&approved).await?;
    assert_eq!(request.status, IntegrationRequestStatus::Done);
    assert_eq!(request.comment, None);

    Ok(())
}

#[laravel::test]
async fn the_review_command_shows_the_author_of_a_deleted_account(app: Application) -> laravel::Result<()> {
    let mut author = create!(User::factory() { email: "gone@whisper.test" }).await?;
    create!(IntegrationRequest::factory() {
        user_id: author.id,
        status: IntegrationRequestStatus::Approved,
    })
    .await?;
    update!(author {
        deleted_at: Some(laravel::now().timestamp())
    })
    .await?;

    app.command("integration-requests:review --all")
        .expects_question("Which request do you want to update? (number)", "0")
        .await
        .assert_failed()
        .assert_output_contains("gone@whisper.test")
        .assert_error_output_contains("That number is not on the list.");

    Ok(())
}
