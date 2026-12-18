//! The analysis that opens the monthly summary: `AnalysisWriterTest.php`, the send's hold and
//! give-up from `MonthlySummaryEmailTest.php`, and `--ai` from `PreviewMonthlySummaryCommandTest.php`.
//! The model is a faked Gemini: no provider is ever reached.

use app::enums::CategoryType;
use app::jobs::drip::SendMonthlySummaryEmailJob;
use app::mail::drip::MonthlySummaryEmail;
use app::models::{Account, Category, MonthlySummary, Transaction, User, UserMailLog};
use app::services::ai::client::AiError;
use app::services::monthly_summary::analysis;
use app::services::monthly_summary::card::DISK;
use laravel::http::client::{self as http, FakeHandler};
use laravel::mail;
use laravel::model::create;
use laravel::queue;
use laravel::storage;
use laravel::testing::prelude::*;
use laravel::time::ToSpan;
use serde_json::json;

mod support;

use support::chromium::chromium;

const GEMINI: &str = "gemini.test/*";

fn configured(attempts: &'static str) -> Application {
    app::testing::configure()
        .with_env("GEMINI_API_KEY", "test-key")
        .with_env("GEMINI_URL", "https://gemini.test/v1beta/")
        .with_env("AI_MONTHLY_SUMMARY_ATTEMPTS", attempts)
        .create()
}

fn two_attempts() -> Application {
    configured("2")
}

fn three_attempts() -> Application {
    configured("3")
}

fn switched_off() -> Application {
    app::testing::configure()
        .with_env("GEMINI_API_KEY", "test-key")
        .with_env("GEMINI_URL", "https://gemini.test/v1beta/")
        .with_env("AI_MONTHLY_SUMMARY_ENABLED", "false")
        .create()
}

fn short_analyses() -> Application {
    app::testing::configure()
        .with_env("GEMINI_API_KEY", "test-key")
        .with_env("GEMINI_URL", "https://gemini.test/v1beta/")
        .with_env("AI_MONTHLY_SUMMARY_MAX_LENGTH", "20")
        .create()
}

/// What Gemini's Interactions API answers when the model writes `text`.
fn written(text: &str) -> http::FakeResponse {
    http::response().json(json!({
        "id": "interaction",
        "status": "completed",
        "steps": [{ "type": "model_output", "content": [{ "type": "text", "text": text }] }],
    }))
}

/// The failures laravel/ai fails over on (`transient provider failures`): overloaded and
/// unreachable. A 503 with no `Retry-After` isn't waited out in place.
/// A named failure Gemini answers with.
type Failure = (&'static str, fn() -> FakeHandler);

fn transient_failures() -> [Failure; 2] {
    [
        ("provider overloaded", || {
            http::response()
                .status(503)
                .json(json!({ "error": { "message": "overloaded" } }))
                .into()
        }),
        ("provider unreachable", http::failed_connection),
    ]
}

/// `readerAwaitingAnalysis()`, consenting: billing is off in tests, so everyone is on the plan.
async fn reader_awaiting_analysis() -> laravel::Result<(MonthlySummary, User)> {
    let mut user = create!(User::factory().onboarded() { currency_code: "EUR", locale: Some("en".to_owned()) }).await?;
    user.record_ai_consent().await?;
    let space = user.active_space().await?;
    let summary = create!(MonthlySummary::factory() { user_id: user.id, space_id: space.id }).await?;

    Ok((summary, user))
}

fn is_transient(error: &laravel::Error) -> bool {
    error.downcast_ref::<AiError>().is_some_and(AiError::is_transient)
}

#[laravel::test(app = two_attempts)]
async fn it_spends_every_attempt_on_a_transient_provider_failure_before_handing_it_back(
    _app: Application,
) -> laravel::Result<()> {
    let (summary, user) = reader_awaiting_analysis().await?;

    for (name, failure) in transient_failures() {
        let http = http::fake().with(GEMINI, failure());

        let drafted = analysis::draft(&summary, &user).await;

        assert!(drafted.as_ref().is_err_and(is_transient), "{name}");
        http.assert_sent_count(2);
    }

    Ok(())
}

#[laravel::test(app = three_attempts)]
async fn it_recovers_when_a_later_attempt_gets_through(_app: Application) -> laravel::Result<()> {
    let (summary, user) = reader_awaiting_analysis().await?;

    for (name, failure) in transient_failures() {
        let http = http::fake().with(
            GEMINI,
            http::sequence()
                .push(failure())
                .push(written("A steady month: you saved more than you spent.")),
        );

        let drafted = analysis::draft(&summary, &user).await?;

        assert_eq!(
            drafted.as_deref(),
            Some("A steady month: you saved more than you spent."),
            "{name}"
        );
        http.assert_sent_count(2);
    }

    Ok(())
}

#[laravel::test(app = three_attempts)]
async fn it_gives_up_on_an_unexpected_failure_without_burning_the_remaining_attempts(
    _app: Application,
) -> laravel::Result<()> {
    let (summary, user) = reader_awaiting_analysis().await?;
    let http = http::fake().with(
        GEMINI,
        http::response()
            .status(400)
            .json(json!({ "error": { "message": "bad" } })),
    );

    assert_eq!(analysis::draft(&summary, &user).await?, None);
    http.assert_sent_count(1);

    Ok(())
}

/// The kill switch exists to stop paying for generations: an entitled, consenting reader must not
/// reach the model either.
#[laravel::test(app = switched_off)]
async fn it_asks_no_model_at_all_while_the_analysis_is_switched_off(_app: Application) -> laravel::Result<()> {
    let (mut summary, user) = reader_awaiting_analysis().await?;
    let http = http::fake().with(GEMINI, written("Should never be written."));

    assert!(app::services::monthly_summary::analysis_eligible(&user).await?);
    assert_eq!(analysis::write(&mut summary, &user).await?, None);
    http.assert_nothing_sent();
    assert!(MonthlySummary::find_or_fail(summary.id).await?.ai_analysis.is_none());

    Ok(())
}

/// Written once and kept: a retried send never pays for a second generation.
#[laravel::test(app = three_attempts)]
async fn it_stores_the_analysis_and_never_asks_twice(_app: Application) -> laravel::Result<()> {
    let (mut summary, user) = reader_awaiting_analysis().await?;
    let http = http::fake().with(GEMINI, written("  ```Groceries drove `it`.```\n"));

    assert_eq!(
        analysis::write(&mut summary, &user).await?.as_deref(),
        Some("Groceries drove it.")
    );
    assert_eq!(
        analysis::write(&mut summary, &user).await?.as_deref(),
        Some("Groceries drove it.")
    );

    http.assert_sent_count(1);
    let stored = MonthlySummary::find_or_fail(summary.id).await?;
    assert_eq!(stored.ai_analysis.as_deref(), Some("Groceries drove it."));
    assert!(stored.ai_generated_at.is_some());

    Ok(())
}

#[laravel::test(app = short_analyses)]
async fn a_runaway_answer_is_cut_to_the_bound_ellipsis_included(_app: Application) -> laravel::Result<()> {
    let (summary, user) = reader_awaiting_analysis().await?;
    let _http = http::fake().with(GEMINI, written("Groceries drove the whole month up."));

    assert_eq!(
        analysis::draft(&summary, &user).await?.as_deref(),
        Some("Groceries drove the…")
    );

    Ok(())
}

#[laravel::test(app = three_attempts)]
async fn an_empty_answer_is_no_analysis(_app: Application) -> laravel::Result<()> {
    let (summary, user) = reader_awaiting_analysis().await?;
    let _http = http::fake().with(GEMINI, written(" `` \n"));

    assert_eq!(analysis::draft(&summary, &user).await?, None);

    Ok(())
}

/// The model gets the figures already written the way the reader sees them, in their region's
/// format, and never a raw amount in minor units.
#[laravel::test]
async fn the_payload_carries_formatted_figures_only(_app: Application) -> laravel::Result<()> {
    let payload = json!({
        "currency": "EUR",
        "net_worth": { "current": 352_000, "diff_percent": 10.8, "history": [{ "month": "2026-07", "value": 1050 }] },
        "categories": { "top": [{ "name": "Groceries", "amount": 14_900.0, "share": 27.6 }], "extra": {} },
        "goal": null,
    });

    assert_eq!(
        analysis::payload_for(&payload, "es-ES"),
        "{\"currency\":\"EUR\",\"net_worth\":{\"current\":\"3.520,00\u{202f}€\",\"diff_percent\":\"10,8\u{202f}%\",\"history\":[{\"month\":\"2026-07\",\"value\":\"10,50\u{202f}€\"}]},\"categories\":{\"top\":[{\"name\":\"Groceries\",\"amount\":\"149,00\u{202f}€\",\"share\":\"27,6\u{202f}%\"}],\"extra\":[]},\"goal\":null}"
    );

    Ok(())
}

/// The factory's payload stores 352000 for €3,520.00: the model only ever sees it formatted, and
/// counts, which are not money, untouched.
#[laravel::test]
async fn it_hands_the_model_amounts_a_person_can_read_not_minor_units(_app: Application) -> laravel::Result<()> {
    let (summary, _) = reader_awaiting_analysis().await?;

    let payload: serde_json::Value = serde_json::from_str(&analysis::payload_for(&summary.payload, "es"))?;

    assert_eq!(payload["cashflow"]["income"], "3.850,00\u{202F}€");
    assert_eq!(payload["cashflow"]["savings_rate"], "35,5\u{202F}%");
    assert_eq!(payload["categories"]["top"][0]["amount"], "890,00\u{202F}€");
    assert_eq!(payload["budgets"]["overspent"][0]["over_by"], "82,40\u{202F}€");
    assert_eq!(payload["goal"]["target"], "5.000,00\u{202F}€");
    assert_eq!(payload["budgets"]["met"], 4);
    assert_eq!(payload["todos"]["uncategorised"]["count"], 12);

    Ok(())
}

fn job_for(summary: &MonthlySummary, user: &User) -> SendMonthlySummaryEmailJob {
    SendMonthlySummaryEmailJob {
        user: user.clone(),
        summary: summary.clone(),
    }
}

async fn send_logged(summary: &MonthlySummary) -> laravel::Result<bool> {
    UserMailLog::query()
        .filter(UserMailLog::user_id.eq(summary.user_id))
        .exists()
        .await
}

/// A provider wobble postpones the send instead of spending the month's one report on a summary
/// with the section missing.
#[laravel::test(app = two_attempts)]
async fn it_holds_the_report_rather_than_handing_a_paying_reader_an_analysis_less_one(
    app: Application,
) -> laravel::Result<()> {
    let fake = mail::fake();
    let _queue = queue::fake();
    let _http = http::fake().with(GEMINI, http::failed_connection());
    let (summary, user) = reader_awaiting_analysis().await?;

    app.job(job_for(&summary, &user))
        .attempt(1)
        .await
        .assert_released_after(30.minutes());

    fake.assert_queued_times::<MonthlySummaryEmail>(0);
    assert!(MonthlySummary::find_or_fail(summary.id).await?.sent_at.is_none());
    assert!(!send_logged(&summary).await?);

    Ok(())
}

/// Another release on the last attempt would drop the job in `failed_jobs` and the reader would get
/// no report at all.
#[laravel::test(app = two_attempts)]
async fn it_sends_the_report_without_the_analysis_once_the_retries_are_spent(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake(DISK)?;
    let (_chromium, _) = chromium();
    let fake = mail::fake();
    let _queue = queue::fake();
    let _http = http::fake().with(GEMINI, http::failed_connection());
    let (summary, user) = reader_awaiting_analysis().await?;

    app.job(job_for(&summary, &user)).attempt(5).await.assert_succeeded();

    fake.assert_queued_where::<MonthlySummaryEmail>(|mail| mail.mailable().analysis.is_none() && mail.mailable().pro);
    assert!(MonthlySummary::find_or_fail(summary.id).await?.sent_at.is_some());
    assert!(send_logged(&summary).await?);

    Ok(())
}

#[laravel::test(app = three_attempts)]
async fn the_send_carries_the_analysis_it_just_wrote(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake(DISK)?;
    let (_chromium, _) = chromium();
    let fake = mail::fake();
    let _queue = queue::fake();
    let _http = http::fake().with(GEMINI, written("Groceries drove it."));
    let (summary, user) = reader_awaiting_analysis().await?;

    app.job(job_for(&summary, &user)).await.assert_succeeded();

    fake.assert_queued_where::<MonthlySummaryEmail>(|mail| {
        mail.mailable().analysis.as_deref() == Some("Groceries drove it.")
    });

    Ok(())
}

/// A Spanish reader with the last two months booked (`previewSource()`).
async fn preview_source() -> laravel::Result<User> {
    let user = create!(User::factory().onboarded() { currency_code: "EUR", locale: Some("es".to_owned()) }).await?;
    let account = create!(Account::factory() { user_id: user.id, currency_code: "EUR" }).await?;
    let category = create!(Category::factory() { user_id: user.id, r#type: CategoryType::Expense }).await?;
    let this_month = laravel::now().date().first_of_month();
    for ago in [1, 2] {
        create!(Transaction::factory() {
            user_id: user.id,
            account_id: account.id,
            category_id: Some(category.id),
            currency_code: "EUR",
            amount: -50000,
            transaction_date: this_month.saturating_sub(ago.months()).saturating_add(3.days()),
        })
        .await?;
    }

    Ok(user)
}

fn preview(source: &User, case: &str) -> String {
    format!(
        "email:monthly-summary-preview look@whisper.test --source={} --type={case} --ai",
        source.email
    )
}

/// Storing it would be worse than useless: the real send reads `ai_analysis` first.
#[laravel::test(app = three_attempts)]
async fn ai_writes_the_analysis_with_the_model_once_and_stores_none_of_it(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake(DISK)?;
    let (_chromium, _) = chromium();
    let fake = mail::fake();
    let http = http::fake().with(GEMINI, written("El modelo ha escrito esto."));
    let source = preview_source().await?;

    app.command(&format!(
        "email:monthly-summary-preview look@whisper.test --source={} --ai",
        source.email
    ))
    .await
    .assert_successful();

    http.assert_sent_count(1);
    fake.assert_sent_where::<MonthlySummaryEmail>(|mail| {
        mail.mailable().analysis.as_deref() == Some("El modelo ha escrito esto.")
    });
    assert!(
        !MonthlySummary::query()
            .filter(MonthlySummary::ai_analysis.is_not_null())
            .exists()
            .await?
    );

    Ok(())
}

#[laravel::test(app = three_attempts)]
async fn ai_never_asks_the_model_for_a_case_that_carries_no_analysis(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake(DISK)?;
    let (_chromium, _) = chromium();
    let fake = mail::fake();
    let http = http::fake().with(GEMINI, written("Should never be written."));
    let source = preview_source().await?;

    app.command(&preview(&source, "free")).await.assert_successful();

    http.assert_nothing_sent();
    fake.assert_sent_times::<MonthlySummaryEmail>(1);

    Ok(())
}

/// A preview has nowhere to come back to, and an empty block would read as the locked one.
#[laravel::test(app = two_attempts)]
async fn ai_falls_back_to_the_sample_text_when_the_model_has_no_analysis_to_give(
    app: Application,
) -> laravel::Result<()> {
    let _disk = storage::fake(DISK)?;
    let (_chromium, _) = chromium();
    let source = preview_source().await?;

    // The model cannot be reached, or gives up.
    for answer in [http::failed_connection(), written("").into()] {
        let fake = mail::fake();
        let _http = http::fake().with(GEMINI, answer);

        app.command(&preview(&source, "pro"))
            .await
            .assert_successful()
            .assert_error_output_contains("falling back to the sample text");

        fake.assert_sent_where::<MonthlySummaryEmail>(|mail| {
            mail.mailable()
                .analysis
                .as_deref()
                .is_some_and(|analysis| analysis.contains("[TEXTO DE MUESTRA]"))
        });
    }

    Ok(())
}
