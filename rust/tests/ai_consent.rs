//! The AI consent (`AiConsentTest.php`, `DeleteAiConsentCommandTest.php`), the gates it opens
//! (`AiCategorizationGateTest.php`, `AiImportMappingGateTest.php`) and the backfill it starts.

use app::jobs::ProgressStatus;
use app::jobs::ai::{CategorizationProgress, CategorizeUncategorizedTransactionsJob};
use app::models::{Account, AiConsent, Transaction, User};
use app::services::ai::gate;
use laravel::model::create;
use laravel::queue;
use laravel::testing::prelude::*;
use serde_json::json;

async fn eligible_user() -> laravel::Result<User> {
    let user = User::factory().onboarded().create().await?;
    user.record_ai_consent().await?;

    Ok(user)
}

async fn uncategorized_transactions(user: &User, count: usize) -> laravel::Result<()> {
    let account = create!(Account::factory() { user_id: user.id }).await?;
    for _ in 0..count {
        create!(Transaction::factory() { user_id: user.id, account_id: account.id, category_id: None }).await?;
    }

    Ok(())
}

async fn consents_of(user: &User) -> laravel::Result<Vec<AiConsent>> {
    AiConsent::query().filter(AiConsent::user_id.eq(user.id)).get().await
}

#[laravel::test]
async fn it_records_a_consent_and_reports_it_as_active(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    assert!(!user.has_active_ai_consent().await?);

    let consent = user.record_ai_consent().await?;

    assert_eq!(consent.scope, AiConsent::SCOPE_FINANCE);
    assert_eq!(consent.version, "1");
    assert!(user.has_active_ai_consent().await?);

    Ok(())
}

#[laravel::test]
async fn it_does_not_duplicate_consent_rows_for_the_same_version(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    user.record_ai_consent().await?;
    user.record_ai_consent().await?;

    assert_eq!(consents_of(&user).await?.len(), 1);

    Ok(())
}

#[laravel::test]
async fn it_revokes_an_active_consent(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    user.record_ai_consent().await?;

    user.revoke_ai_consent().await?;

    assert!(!user.has_active_ai_consent().await?);
    assert!(consents_of(&user).await?[0].revoked_at.is_some());

    Ok(())
}

#[laravel::test]
async fn it_treats_consent_from_a_previous_version_as_inactive(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    create!(AiConsent::factory() { user_id: user.id, version: "legacy-0" }).await?;

    assert!(!user.has_active_ai_consent().await?);

    Ok(())
}

#[laravel::test]
async fn it_dismisses_the_consent_prompt_idempotently(app: Application) -> laravel::Result<()> {
    app.freeze_time();
    let mut user = User::factory().create().await?;

    user.dismiss_ai_consent_prompt().await?;
    let dismissed_at = User::find_or_fail(user.id).await?.ai_consent_prompt_dismissed_at;
    app.travel(5.minutes());
    user.dismiss_ai_consent_prompt().await?;

    assert!(dismissed_at.is_some());
    assert_eq!(
        User::find_or_fail(user.id).await?.ai_consent_prompt_dismissed_at,
        dismissed_at
    );

    Ok(())
}

#[laravel::test]
async fn granting_consent_marks_the_prompt_as_dismissed(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    app.post("/ai/consent").acting_as(&user).await.assert_ok();

    let user = User::find_or_fail(user.id).await?;
    assert!(user.ai_consent_prompt_dismissed_at.is_some());
    assert!(user.has_active_ai_consent().await?);

    Ok(())
}

#[laravel::test]
async fn the_prompt_can_be_dismissed_without_granting_consent(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    app.post("/ai/consent/dismiss")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_json(json!({ "dismissed": true }));

    let user = User::find_or_fail(user.id).await?;
    assert!(user.ai_consent_prompt_dismissed_at.is_some());
    assert!(!user.has_active_ai_consent().await?);

    Ok(())
}

#[laravel::test]
async fn consent_can_be_revoked(app: Application) -> laravel::Result<()> {
    let user = eligible_user().await?;

    app.delete("/ai/consent")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_json(json!({ "consented": false }));

    assert!(!user.has_active_ai_consent().await?);

    Ok(())
}

#[laravel::test]
async fn the_backfill_waits_while_the_user_is_still_onboarding(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let user = User::factory().not_onboarded().create().await?;
    uncategorized_transactions(&user, 3).await?;

    app.post("/ai/consent")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_json(json!({ "consented": true, "categorization": null }));

    queue.assert_not_pushed::<CategorizeUncategorizedTransactionsJob>();

    Ok(())
}

#[laravel::test]
async fn the_backfill_starts_for_a_user_past_onboarding(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let mut user = User::factory().onboarded().create().await?;
    user.dismiss_ai_consent_prompt().await?;
    uncategorized_transactions(&user, 3).await?;

    let response = app.post("/ai/consent").acting_as(&user).await;

    response.assert_ok();
    let body = response.json();
    assert_eq!(body["categorization"]["total"], 3);
    queue.assert_pushed_where::<CategorizeUncategorizedTransactionsJob>(|job| {
        job.user.id == user.id && job.queue() == "ai"
    });
    let job_id = body["categorization"]["job_id"].as_str().expect("a job id");
    app.get(format!("/ai/categorization/{job_id}/status"))
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_json(json!({ "status": "pending", "processed": 0, "total": 3, "applied": 0 }));

    Ok(())
}

#[laravel::test]
async fn a_second_backfill_is_not_queued_while_one_is_pending(_app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let user = eligible_user().await?;

    CategorizeUncategorizedTransactionsJob::dispatch_for(user.clone(), "first".to_owned()).await?;
    CategorizeUncategorizedTransactionsJob::dispatch_for(user.clone(), "second".to_owned()).await?;

    queue.assert_pushed_times::<CategorizeUncategorizedTransactionsJob>(1);

    Ok(())
}

#[laravel::test]
async fn an_unknown_backfill_is_not_found(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    app.get("/ai/categorization/nope/status")
        .acting_as(&user)
        .await
        .assert_status(404)
        .assert_json(json!({ "message": "Job not found." }));

    Ok(())
}

#[laravel::test]
async fn the_backfill_is_done_at_once_for_a_user_the_gate_turns_away(app: Application) -> laravel::Result<()> {
    let user = User::factory().onboarded().create().await?;

    app.job(CategorizeUncategorizedTransactionsJob {
        user: user.clone(),
        job_id: "job".to_owned(),
    })
    .await
    .assert_succeeded();

    let progress = CategorizationProgress::get(&CategorizeUncategorizedTransactionsJob::cache_key(user.id, "job"))
        .await
        .expect("the progress");
    assert_eq!(progress.status, ProgressStatus::Done);
    assert_eq!(progress.total, 0);

    Ok(())
}

#[laravel::test]
async fn the_categorization_gate_lets_an_enabled_pro_consenting_user_through(_app: Application) -> laravel::Result<()> {
    assert!(gate::categorization_allows(&eligible_user().await?).await?);
    assert!(!gate::categorization_allows(&User::factory().create().await?).await?);

    Ok(())
}

fn app_with_categorization_off() -> Application {
    app::testing::configure()
        .with_env("AI_CATEGORIZATION_ENABLED", "false")
        .create()
}

#[laravel::test(app = app_with_categorization_off)]
async fn the_categorization_gate_is_shut_by_the_kill_switch(_app: Application) -> laravel::Result<()> {
    assert!(!gate::categorization_allows(&eligible_user().await?).await?);

    Ok(())
}

fn app_with_subscriptions() -> Application {
    app::testing::configure()
        .with_env("SUBSCRIPTIONS_ENABLED", "true")
        .with_env("TYPESAFE_API_KEY", "test-key")
        .create()
}

#[laravel::test(app = app_with_subscriptions)]
async fn the_categorization_gate_turns_away_a_user_without_the_paid_plan(_app: Application) -> laravel::Result<()> {
    assert!(!gate::categorization_allows(&eligible_user().await?).await?);

    Ok(())
}

#[laravel::test(app = app_with_subscriptions)]
async fn the_import_mapping_gate_needs_no_consent(_app: Application) -> laravel::Result<()> {
    let free = User::factory().create().await?;
    let pro = User::factory().subscribed("active").create().await?;

    assert!(gate::import_mapping_allows(&free).await?);
    assert!(!pro.has_active_ai_consent().await?);
    assert!(gate::import_mapping_allows(&pro).await?);

    Ok(())
}

fn app_without_free_import_mapping() -> Application {
    app::testing::configure()
        .with_env("SUBSCRIPTIONS_ENABLED", "true")
        .with_env("TYPESAFE_API_KEY", "test-key")
        .with_env("AI_IMPORT_MAPPING_FREE_USERS_ENABLED", "false")
        .create()
}

#[laravel::test(app = app_without_free_import_mapping)]
async fn the_import_mapping_gate_can_leave_free_users_out(_app: Application) -> laravel::Result<()> {
    assert!(!gate::import_mapping_allows(&User::factory().create().await?).await?);
    assert!(gate::import_mapping_allows(&User::factory().subscribed("active").create().await?).await?);

    Ok(())
}

fn app_with_import_mapping_off() -> Application {
    app::testing::configure()
        .with_env("TYPESAFE_API_KEY", "test-key")
        .with_env("AI_IMPORT_MAPPING_ENABLED", "false")
        .create()
}

#[laravel::test(app = app_with_import_mapping_off)]
async fn the_import_mapping_gate_is_shut_by_its_kill_switch(_app: Application) -> laravel::Result<()> {
    assert!(!gate::import_mapping_allows(&User::factory().create().await?).await?);

    Ok(())
}

#[laravel::test]
async fn the_import_mapping_gate_needs_a_typesafe_key(_app: Application) -> laravel::Result<()> {
    assert!(!gate::import_mapping_allows(&User::factory().create().await?).await?);

    Ok(())
}

#[laravel::test]
async fn delete_consent_removes_every_record_of_the_user(app: Application) -> laravel::Result<()> {
    let user = create!(User::factory() { email: "lucia@example.com" }).await?;
    user.record_ai_consent().await?;
    create!(AiConsent::factory().revoked() { user_id: user.id }).await?;

    app.command("ai:delete-consent lucia@example.com")
        .await
        .assert_successful()
        .assert_error_output_contains("Deleted AI consent");

    assert!(consents_of(&user).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn delete_consent_reports_a_user_without_any(app: Application) -> laravel::Result<()> {
    create!(User::factory() { email: "no-consent@example.com" }).await?;

    app.command("ai:delete-consent no-consent@example.com")
        .await
        .assert_successful()
        .assert_error_output_contains("no AI consent on record");

    Ok(())
}

#[laravel::test]
async fn delete_consent_fails_for_an_unknown_user(app: Application) {
    app.command("ai:delete-consent ghost@example.com")
        .await
        .assert_failed()
        .assert_error_output_contains("not found");
}

fn processing() -> CategorizationProgress {
    CategorizationProgress {
        status: ProgressStatus::Processing,
        processed: 1,
        total: 4,
        applied: 1,
    }
}

#[laravel::test]
async fn it_returns_categorization_progress_from_the_status_endpoint(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    processing()
        .put(&CategorizeUncategorizedTransactionsJob::cache_key(user.id, "job-123"))
        .await?;

    app.get("/ai/categorization/job-123/status")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_json(json!({ "status": "processing", "processed": 1, "total": 4, "applied": 1 }));

    Ok(())
}

#[laravel::test]
async fn it_marks_the_cache_as_failed_and_preserves_counts_when_the_job_fails(
    _app: Application,
) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let key = CategorizeUncategorizedTransactionsJob::cache_key(user.id, "failed-job");
    CategorizationProgress {
        status: ProgressStatus::Processing,
        processed: 3,
        total: 10,
        applied: 2,
    }
    .put(&key)
    .await?;

    CategorizeUncategorizedTransactionsJob::mark_failed(user.id, "failed-job").await?;

    let progress = CategorizationProgress::get(&key).await.expect("the progress is kept");
    assert_eq!(
        (progress.status, progress.processed, progress.total, progress.applied),
        (ProgressStatus::Failed, 3, 10, 2)
    );

    Ok(())
}
