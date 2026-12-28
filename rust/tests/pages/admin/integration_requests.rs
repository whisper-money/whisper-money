//! The integration requests page and its status form (`AdminIntegrationRequestTest.php`).
//! `the_page_and_its_form_match_the_recording_over_random_requests` replays
//! `fixtures/admin-integration-requests.json`.

use app::enums::IntegrationRequestStatus;
use app::models::{IntegrationRequest, User};
use laravel::db;
use laravel::model::create;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde::Deserialize;
use serde_json::{Map, Value, json};

use super::cross_check::{UserRow, insert, restore_users};
use super::{admin, admin_app};
use crate::support::first_difference;

async fn request_in(status: IntegrationRequestStatus) -> laravel::Result<IntegrationRequest> {
    let author = User::factory().create().await?;
    create!(IntegrationRequest::factory() { user_id: author.id, status: status }).await
}

async fn reloaded(request: &IntegrationRequest) -> laravel::Result<IntegrationRequest> {
    IntegrationRequest::find(request.id)
        .await?
        .ok_or_else(|| laravel::Error::msg("the request is still there"))
}

#[laravel::test(app = admin_app)]
async fn the_page_lists_every_request_most_voted_first_with_its_voters(app: Application) -> laravel::Result<()> {
    let admin = admin().await?;
    let voter = User::factory().create().await?;
    let approved = request_in(IntegrationRequestStatus::Approved).await?;
    for user in [&admin, &admin, &voter] {
        create!(app::models::IntegrationRequestVote::factory() { integration_request_id: approved.id, user_id: user.id })
            .await?;
    }
    let pending = request_in(IntegrationRequestStatus::Pending).await?;
    create!(app::models::IntegrationRequestVote::factory() { integration_request_id: pending.id, user_id: voter.id })
        .await?;
    let rejected = request_in(IntegrationRequestStatus::Rejected).await?;

    app.get("/admin/integration-requests")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia()
        .component("admin/integration-requests")
        .has_count("integrationRequests", 3)
        .equals("integrationRequests.0.id", approved.id.to_string())
        .equals("integrationRequests.0.votes_count", 3)
        .equals("integrationRequests.0.voters_count", 2)
        .equals("integrationRequests.1.id", pending.id.to_string())
        .equals("integrationRequests.2.id", rejected.id.to_string())
        .equals("integrationRequests.2.voters_count", 0);

    Ok(())
}

#[laravel::test(app = admin_app)]
async fn anyone_but_the_admin_gets_a_404_and_changes_nothing(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let request = request_in(IntegrationRequestStatus::Pending).await?;

    app.get("/admin/integration-requests")
        .acting_as(&user)
        .await
        .assert_not_found();
    app.patch(format!("/admin/integration-requests/{}", request.id))
        .acting_as(&user)
        .json(json!({ "status": "approved" }))
        .await
        .assert_not_found();
    assert_eq!(reloaded(&request).await?.status, IntegrationRequestStatus::Pending);

    Ok(())
}

#[laravel::test(app = admin_app)]
async fn the_admin_moves_a_request_and_goes_back(app: Application) -> laravel::Result<()> {
    let admin = admin().await?;
    let request = request_in(IntegrationRequestStatus::Pending).await?;

    app.patch(format!("/admin/integration-requests/{}", request.id))
        .acting_as(&admin)
        .from("http://localhost/admin")
        .json(json!({ "status": "approved" }))
        .await
        .assert_redirect_to("http://localhost/admin");
    assert_eq!(reloaded(&request).await?.status, IntegrationRequestStatus::Approved);

    Ok(())
}

#[laravel::test(app = admin_app)]
async fn not_doable_needs_a_comment_and_keeps_it_while_other_statuses_drop_it(app: Application) -> laravel::Result<()> {
    let admin = admin().await?;
    let request = request_in(IntegrationRequestStatus::Approved).await?;
    let uri = format!("/admin/integration-requests/{}", request.id);

    app.patch(&uri)
        .acting_as(&admin)
        .json(json!({ "status": "not_doable" }))
        .await
        .assert_invalid_messages(&[("comment", "Tell users why this integration is not doable.")]);
    assert_eq!(reloaded(&request).await?.status, IntegrationRequestStatus::Approved);

    app.patch(&uri)
        .acting_as(&admin)
        .json(json!({ "status": "not_doable", "comment": "The bank has no open banking API." }))
        .await
        .assert_status(302);
    let marked = reloaded(&request).await?;
    assert_eq!(marked.status, IntegrationRequestStatus::NotDoable);
    assert_eq!(marked.comment.as_deref(), Some("The bank has no open banking API."));

    app.patch(&uri)
        .acting_as(&admin)
        .json(json!({ "status": "done", "comment": "Ignored" }))
        .await
        .assert_status(302);
    let done = reloaded(&request).await?;
    assert_eq!(done.status, IntegrationRequestStatus::Done);
    assert_eq!(done.comment, None);

    app.patch(&uri)
        .acting_as(&admin)
        .json(json!({ "status": "in_progress", "comment": "Talking to the bank." }))
        .await
        .assert_status(302);
    assert_eq!(
        reloaded(&request).await?.comment.as_deref(),
        Some("Talking to the bank.")
    );

    for body in [json!({ "status": "shipped" }), json!({ "comment": "No status" })] {
        app.patch(&uri)
            .acting_as(&admin)
            .json(body)
            .await
            .assert_invalid(&["status"]);
    }
    app.patch(&uri)
        .acting_as(&admin)
        .json(json!({ "status": "in_progress", "comment": "a".repeat(1001) }))
        .await
        .assert_invalid(&["comment"]);
    assert_eq!(reloaded(&request).await?.status, IntegrationRequestStatus::InProgress);

    Ok(())
}

#[laravel::test(app = admin_app)]
async fn the_missing_comment_is_asked_for_in_the_admins_language(app: Application) -> laravel::Result<()> {
    let admin = create!(User::factory() { email: super::ADMIN_EMAIL, locale: Some("es".to_owned()) }).await?;
    let request = request_in(IntegrationRequestStatus::Pending).await?;

    app.patch(format!("/admin/integration-requests/{}", request.id))
        .acting_as(&admin)
        .json(json!({ "status": "not_doable" }))
        .await
        .assert_invalid_messages(&[(
            "comment",
            "Explica a los usuarios por qué esta integración no es viable.",
        )]);

    Ok(())
}

#[laravel::test(app = admin_app)]
async fn an_id_that_is_no_request_is_a_404(app: Application) -> laravel::Result<()> {
    let admin = admin().await?;

    for id in ["not-a-uuid", "9b1deb4d-3b7d-4bad-9bdd-2b0d7b3dcb6d"] {
        app.patch(format!("/admin/integration-requests/{id}"))
            .acting_as(&admin)
            .json(json!({ "status": "approved" }))
            .await
            .assert_not_found();
    }

    Ok(())
}

#[laravel::test(app = admin_app)]
async fn the_status_form_sent_by_inertia_goes_back_with_a_303(app: Application) -> laravel::Result<()> {
    let admin = admin().await?;
    let request = request_in(IntegrationRequestStatus::Pending).await?;

    app.patch(format!("/admin/integration-requests/{}", request.id))
        .acting_as(&admin)
        .from("http://localhost/admin/integration-requests")
        .header("x-inertia", "true")
        .json(json!({ "status": "approved" }))
        .await
        .assert_status(303)
        .assert_redirect_to("http://localhost/admin/integration-requests");

    Ok(())
}

#[derive(Deserialize)]
struct Case {
    now: String,
    later: String,
    users: Vec<UserRow>,
    integration_requests: Vec<Map<String, Value>>,
    votes: Vec<Map<String, Value>>,
    target: String,
    body: Value,
    referer: Option<String>,
    status: u16,
    location: Option<String>,
    errors: Option<Value>,
    after: Option<Value>,
    page: Value,
}

#[laravel::test(app = admin_app)]
async fn the_page_and_its_form_match_the_recording_over_random_requests(app: Application) -> laravel::Result<()> {
    let cases: Vec<Case> = serde_json::from_str(include_str!("../../fixtures/admin-integration-requests.json"))?;
    assert!(cases.len() >= 200, "the fixture has {} cases", cases.len());

    for (index, case) in cases.iter().enumerate() {
        for table in ["integration_request_votes", "integration_requests", "users"] {
            db::table(table).delete().await?;
        }
        app.travel_to(case.now.parse::<Timestamp>()?);
        let admin = restore_users(&case.users).await?;
        for row in &case.integration_requests {
            insert("integration_requests", row).await?;
        }
        for row in &case.votes {
            insert("integration_request_votes", row).await?;
        }
        app.travel_to(case.later.parse::<Timestamp>()?);

        let mut patch = app
            .patch(format!("/admin/integration-requests/{}", case.target))
            .acting_as(&admin);
        if let Some(referer) = &case.referer {
            patch = patch.from(referer.as_str());
        }
        let response = patch.json(case.body.clone()).await;
        let status = response.status().as_u16();

        // PHP reads a listed `status` with `$request->enum()`, which throws on an array: reported
        // in the pull request. Here the list is refused as any status the enum doesn't have.
        if case.status == 500 {
            assert_eq!(status, 422, "case {index}: {}", case.body);
            assert!(response.json()["errors"]["status"].is_array(), "case {index}");
        } else {
            assert_eq!(
                status,
                case.status,
                "case {index}: {} answered {}",
                case.body,
                response.json()
            );
            assert_eq!(
                response.header("location").map(str::to_owned),
                case.location,
                "case {index}"
            );
            if let Some(errors) = &case.errors
                && let Some(difference) = first_difference("errors", &response.json()["errors"], errors)
            {
                panic!("case {index} ({}): {difference}", case.body);
            }
        }

        let after = db::table("integration_requests")
            .filter(db::col("id").eq(case.target.as_str()))
            .select(("status", "comment", "updated_at"))
            .first::<(String, Option<String>, Option<Timestamp>)>()
            .await?
            .map(|(status, comment, updated_at)| {
                json!({
                    "status": status,
                    "comment": comment,
                    "updated_at": updated_at.map(|at| at.strftime("%Y-%m-%d %H:%M:%S").to_string()),
                })
            });
        if let Some(difference) = first_difference("after", &json!(after), &json!(case.after)) {
            panic!("case {index} ({} on {}): {difference}", case.body, case.target);
        }

        let page = app.get("/admin/integration-requests").acting_as(&admin).await;
        let rows = page
            .assert_inertia()
            .prop("integrationRequests")
            .cloned()
            .unwrap_or_default();
        if let Some(difference) = first_difference("integrationRequests", &rows, &case.page) {
            panic!("case {index}: {difference}");
        }
    }

    Ok(())
}
