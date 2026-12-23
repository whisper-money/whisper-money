//! The smaller per-user models: AI consents, API and MCP call logs, leads, mail logs, stuck-cohort
//! snapshots, integration requests and the exit surveys.

use app::enums::{
    ApiCredential, CancellationOffer, CancellationOutcome, CancellationReason, DripEmailType, IntegrationRequestStatus,
};
use app::models::{
    AiConsent, ApiRequest, CancellationSurveyResponse, FreePlanSurveyResponse, IntegrationRequest,
    IntegrationRequestVote, McpToolCall, StuckCohortSnapshot, UserLead, UserMailLog,
};
use laravel::db::{self, values};
use laravel::model::create;
use laravel::testing::prelude::*;
use laravel::time::ToSpan;
use laravel::time::civil::date;

fn keys(json: &serde_json::Value) -> Vec<&str> {
    json.as_object().unwrap().keys().map(String::as_str).collect()
}

#[test]
fn the_cancellation_email_counts_as_marketing_while_the_trial_ending_warning_stays_operational() {
    assert!(DripEmailType::SubscriptionCancelled.is_marketing());
    assert!(!DripEmailType::TrialEnding.is_marketing());
}

#[test]
fn the_inactive_banked_email_is_a_marketing_nudge() {
    assert!(DripEmailType::InactiveBanked.is_marketing());
    assert!(DripEmailType::NUDGES.contains(&DripEmailType::InactiveBanked));
}

#[test]
fn every_nudge_shares_the_cooldown_but_the_report_and_the_welcome() {
    for nudge in [
        DripEmailType::InactiveNoBank,
        DripEmailType::ImportHelp,
        DripEmailType::MonthlySummaryReminder,
    ] {
        assert!(DripEmailType::NUDGES.contains(&nudge), "{nudge:?}");
    }
    for other in [
        DripEmailType::MonthlySummary,
        DripEmailType::Welcome,
        DripEmailType::BankTransactionsSynced,
    ] {
        assert!(!DripEmailType::NUDGES.contains(&other), "{other:?}");
    }
}

#[test]
fn drip_email_types_are_stored_as_their_backing_values() {
    for email_type in DripEmailType::ALL {
        assert_eq!(serde_json::to_value(email_type).unwrap(), email_type.as_str());
    }
}

#[test]
fn cancellation_reasons_map_to_stripes_feedback() {
    assert_eq!(CancellationReason::NotUsingEnough.stripe_feedback(), "unused");
    assert_eq!(
        CancellationReason::BankConnectionProblems.stripe_feedback(),
        "missing_features"
    );
    assert_eq!(CancellationReason::DontTrustBank.stripe_feedback(), "other");
}

#[laravel::test]
async fn active_ai_consents_are_unrevoked_ones_to_the_current_text(_app: Application) -> laravel::Result<()> {
    let current = AiConsent::factory().create().await?;
    AiConsent::factory().revoked().create().await?;
    create!(AiConsent::factory() { version: "0" }).await?;

    let active: Vec<_> = AiConsent::query()
        .filter(AiConsent::active(AiConsent::SCOPE_FINANCE).await?)
        .pluck(AiConsent::id)
        .await?;
    assert_eq!(active, [current.id]);

    Ok(())
}

#[laravel::test]
async fn api_requests_are_pruned_after_ninety_days(app: Application) -> laravel::Result<()> {
    let personal = ApiRequest::factory().create().await?;
    let oauth = ApiRequest::factory().oauth("client-1").create().await?;
    assert_eq!(personal.credential, ApiCredential::PersonalAccessToken);
    assert_eq!(
        (oauth.credential, oauth.oauth_client_id.as_deref()),
        (ApiCredential::OAuth, Some("client-1"))
    );
    assert_eq!(serde_json::to_value(&oauth)?["credential"], "oauth");

    assert_eq!(ApiRequest::query().filter(ApiRequest::prunable()).count().await?, 0);
    app.travel(91.days());
    assert_eq!(ApiRequest::query().filter(ApiRequest::prunable()).count().await?, 2);

    let call = McpToolCall::factory().create().await?;
    assert!(["search_transactions", "list_accounts", "get_net_worth"].contains(&call.tool.as_str()));

    Ok(())
}

#[laravel::test]
async fn leads_mail_logs_and_snapshots_keep_their_columns(_app: Application) -> laravel::Result<()> {
    let lead = UserLead::factory().create().await?;
    assert_eq!(lead.locale, "en");
    assert!(lead.position.is_some_and(|position| position >= 500));
    assert!(
        lead.referral_code
            .as_ref()
            .is_some_and(|code| code.len() == 8 && code.to_uppercase() == *code)
    );

    let welcome = UserMailLog::factory().of_type(DripEmailType::Welcome).create().await?;
    assert_eq!(
        (welcome.email_type, welcome.email_identifier.as_str()),
        (DripEmailType::Welcome, "welcome")
    );
    let random = UserMailLog::factory().create().await?;
    assert_eq!(
        serde_json::to_value(random.email_type)?,
        random.email_identifier.as_str()
    );

    db::table("stuck_cohort_snapshots")
        .insert([values! { date: date(2026, 12, 9), onboarded_count: 40_u32, stuck_count: 10_u32, stuck_pct: "25.00" }])
        .await?;
    let snapshot = StuckCohortSnapshot::query().first().await?.unwrap();
    let json = serde_json::to_value(&snapshot)?;
    assert_eq!(json["date"], "2026-12-09T00:00:00.000000Z");
    assert_eq!(json["stuck_pct"], 25.0);

    Ok(())
}

#[laravel::test]
async fn integration_requests_keep_a_comment_only_where_the_status_explains_itself(
    _app: Application,
) -> laravel::Result<()> {
    let mut request = IntegrationRequest::factory().create().await?;
    assert_eq!(request.status, IntegrationRequestStatus::Pending);

    request
        .review(IntegrationRequestStatus::NotDoable, Some("No public API"))
        .await?;
    assert_eq!(request.comment.as_deref(), Some("No public API"));

    request.review(IntegrationRequestStatus::InProgress, Some("  ")).await?;
    assert_eq!(request.comment, None);

    request.review(IntegrationRequestStatus::Approved, Some("Soon")).await?;
    assert_eq!(
        (request.status, request.comment.as_deref()),
        (IntegrationRequestStatus::Approved, None)
    );

    let not_doable = IntegrationRequest::factory().not_doable().create().await?;
    assert!(not_doable.comment.is_some());
    let done = IntegrationRequest::factory()
        .with_status(IntegrationRequestStatus::Done)
        .create()
        .await?;
    assert_eq!(done.status.label(), "Done");

    let vote = IntegrationRequestVote::factory()
        .for_(IntegrationRequestVote::integration_request, &request)
        .create()
        .await?;
    assert_eq!(vote.integration_request_id, request.id);

    let json = serde_json::to_value(IntegrationRequest::find(request.id).await?.unwrap())?;
    assert_eq!(keys(&json), ["id", "name", "url", "status", "comment", "created_at"]);
    assert_eq!(json["status"], "approved");

    Ok(())
}

#[laravel::test]
async fn exit_surveys_record_how_the_flow_ended(_app: Application) -> laravel::Result<()> {
    let mut saved = CancellationSurveyResponse::factory().create().await?;
    assert!(saved.is_pending() && saved.stripe_subscription_id.starts_with("sub_"));

    saved.mark_saved(CancellationOffer::Pause).await?;
    let saved = CancellationSurveyResponse::find(saved.id).await?.unwrap();
    assert_eq!(
        (saved.offer_accepted, saved.outcome),
        (Some(CancellationOffer::Pause), Some(CancellationOutcome::Saved))
    );

    // No longer offered, but recorded by answers from when it was.
    let mut earlier = CancellationSurveyResponse::factory().create().await?;
    earlier.mark_saved(CancellationOffer::Roadmap).await?;
    assert_eq!(
        earlier.fresh().await?.and_then(|answer| answer.offer_accepted),
        Some(CancellationOffer::Roadmap)
    );

    let mut left = CancellationSurveyResponse::factory().create().await?;
    left.mark_canceled().await?;
    assert_eq!(left.outcome, Some(CancellationOutcome::Canceled));
    assert!(
        !CancellationSurveyResponse::factory()
            .canceled()
            .create()
            .await?
            .is_pending()
    );

    let json = serde_json::to_value(&saved)?;
    assert_eq!(json["offer_accepted"], "pause");
    assert_eq!(json["on_trial"], false);

    let free = FreePlanSurveyResponse::factory().create().await?;
    let json = serde_json::to_value(&free)?;
    assert!(["soft", "former-subscriber", "hard"].contains(&json["gate"].as_str().unwrap()));
    assert_eq!(json["converted_at"], serde_json::Value::Null);

    Ok(())
}
